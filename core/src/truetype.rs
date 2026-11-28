//! TrueType parsing, measuring and subsetting for embedded fonts.
//!
//! The parser reads untrusted bytes: every read goes through the bounds-checked big-endian helpers below
//! (`bytes_at`, `be16`, ...), which return `None` instead of indexing out of range, and every size derived
//! from the file is checked against the data that is actually there before anything is allocated.

use crate::Error;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// Largest font file `add_font` accepts.
pub const MAX_FONT_BYTES: usize = 16 << 20;

/// Validated facts about a font. Every metric is in 1/1000 em.
#[derive(Debug, Clone)]
pub(crate) struct FontInfo {
    /// PostScript name restricted to `[A-Za-z0-9_-]`, at most 40 characters; `"Embedded"` if none usable.
    pub ps_name: String,
    pub ascent: i32,
    pub descent: i32,
    pub cap_height: i32,
    /// `[xMin, yMin, xMax, yMax]`.
    pub bbox: [i32; 4],
    pub italic_angle: i32,
    pub stem_v: i32,
    /// PDF FontDescriptor `/Flags`.
    pub flags: u32,
}

fn bad<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::BadFont(msg.into()))
}

// ---------------------------------------------------------------------------------------------------------
// Bounds-checked big-endian reader.

fn bytes_at(d: &[u8], off: usize, len: usize) -> Option<&[u8]> {
    d.get(off..off.checked_add(len)?)
}

fn be16(d: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes_at(d, off, 2)?.try_into().ok()?))
}

fn be16s(d: &[u8], off: usize) -> Option<i16> {
    be16(d, off).map(|v| v as i16)
}

fn be32(d: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes_at(d, off, 4)?.try_into().ok()?))
}

/// `round(v * 1000 / upem)`, halves rounded up.
fn scale(v: i64, upem: u16) -> i32 {
    let u = i64::from(upem.max(1));
    let r = (v.saturating_mul(2000).saturating_add(u)).div_euclid(2 * u);
    r.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

// ---------------------------------------------------------------------------------------------------------
// Validated sfnt view shared by `parse`, `Glyphs` and `subset`.

/// The character-map subtable chosen for lookups; offsets are relative to the `cmap` table.
#[derive(Clone, Copy)]
enum CmapSub {
    /// Format 4: `seg_x2` is `segCountX2`.
    F4 { off: usize, seg_x2: usize },
    /// Format 12: `groups` sequential map groups start 16 bytes into the subtable.
    F12 { off: usize, groups: usize },
}

struct Sfnt<'a> {
    head: &'a [u8],
    hhea: &'a [u8],
    maxp: &'a [u8],
    hmtx: &'a [u8],
    cmap: &'a [u8],
    loca: &'a [u8],
    glyf: &'a [u8],
    os2: Option<&'a [u8]>,
    post: Option<&'a [u8]>,
    name: Option<&'a [u8]>,
    /// `cvt `, `fpgm` and `prep`, when present: glyph instructions call into them, so subsets keep them.
    hinting: [Option<&'a [u8]>; 3],
    units_per_em: u16,
    long_loca: bool,
    num_glyphs: u16,
    num_hmetrics: u16,
    sub: CmapSub,
}

fn require<'a>(t: Option<&'a [u8]>, name: &str) -> Result<&'a [u8], Error> {
    match t {
        Some(t) => Ok(t),
        None => bad(format!("missing required table '{name}'")),
    }
}

fn loca_at(loca: &[u8], long: bool, i: usize) -> Option<usize> {
    if long {
        usize::try_from(be32(loca, i.checked_mul(4)?)?).ok()
    } else {
        usize::from(be16(loca, i.checked_mul(2)?)?).checked_mul(2)
    }
}

impl<'a> Sfnt<'a> {
    fn new(data: &'a [u8]) -> Result<Self, Error> {
        if data.len() > MAX_FONT_BYTES {
            return bad(format!("font file is {} bytes, over the {MAX_FONT_BYTES} byte limit", data.len()));
        }
        let Some(version) = be32(data, 0) else {
            return bad("file is too short to be a font");
        };
        match version {
            0x0001_0000 | 0x7472_7565 => {}
            0x7474_6366 => return bad("TrueType collections (.ttc) are not supported"),
            0x4F54_544F => return bad("OpenType fonts with CFF outlines are not supported; need TrueType glyf outlines"),
            _ => return bad("not a TrueType font (unrecognised sfnt version)"),
        }
        let Some(num_tables) = be16(data, 4).map(usize::from) else {
            return bad("truncated sfnt header");
        };
        if 12 + 16 * num_tables > data.len() {
            return bad("table directory runs past the end of the file");
        }

        let (mut head, mut hhea, mut maxp, mut hmtx) = (None, None, None, None);
        let (mut cmap, mut loca, mut glyf) = (None, None, None);
        let (mut os2, mut post, mut name) = (None, None, None);
        let mut hinting: [Option<&[u8]>; 3] = [None; 3];
        let mut variable = false;
        for i in 0..num_tables {
            let r = 12 + 16 * i;
            let (Some(tag), Some(off), Some(len)) = (bytes_at(data, r, 4), be32(data, r + 8), be32(data, r + 12)) else {
                return bad("truncated table directory");
            };
            let range = usize::try_from(off)
                .ok()
                .zip(usize::try_from(len).ok())
                .and_then(|(o, l)| data.get(o..o.checked_add(l)?));
            let Some(table) = range else {
                return bad(format!("table '{}' extends past the end of the file", tag.escape_ascii()));
            };
            let hint = match tag {
                b"cvt " => Some(0),
                b"fpgm" => Some(1),
                b"prep" => Some(2),
                _ => None,
            };
            if let Some(h) = hint {
                if hinting[h].replace(table).is_some() {
                    return bad(format!("duplicate table '{}'", tag.escape_ascii()));
                }
                continue;
            }
            let slot = match tag {
                b"head" => &mut head,
                b"hhea" => &mut hhea,
                b"maxp" => &mut maxp,
                b"hmtx" => &mut hmtx,
                b"cmap" => &mut cmap,
                b"loca" => &mut loca,
                b"glyf" => &mut glyf,
                b"OS/2" => &mut os2,
                b"post" => &mut post,
                b"name" => &mut name,
                b"fvar" => {
                    variable = true;
                    continue;
                }
                _ => continue,
            };
            if slot.replace(table).is_some() {
                return bad(format!("duplicate table '{}'", tag.escape_ascii()));
            }
        }
        if variable {
            return bad("variable fonts (fvar) are not supported");
        }
        let head = require(head, "head")?;
        let hhea = require(hhea, "hhea")?;
        let maxp = require(maxp, "maxp")?;
        let hmtx = require(hmtx, "hmtx")?;
        let cmap = require(cmap, "cmap")?;
        let loca = require(loca, "loca")?;
        let glyf = require(glyf, "glyf")?;

        if head.len() < 54 {
            return bad("head table is too short");
        }
        if be32(head, 12) != Some(0x5F0F_3CF5) {
            return bad("head table has a bad magic number");
        }
        let units_per_em = be16(head, 18).unwrap_or(0);
        if !(16..=16384).contains(&units_per_em) {
            return bad(format!("unitsPerEm {units_per_em} is outside 16..=16384"));
        }
        let long_loca = match be16s(head, 50) {
            Some(0) => false,
            Some(1) => true,
            _ => return bad("indexToLocFormat is not 0 or 1"),
        };
        let Some(num_glyphs) = be16(maxp, 4) else {
            return bad("maxp table is too short");
        };
        if num_glyphs == 0 {
            return bad("font has no glyphs (numGlyphs is 0)");
        }
        let Some(num_hmetrics) = be16(hhea, 34).filter(|_| hhea.len() >= 36) else {
            return bad("hhea table is too short");
        };
        if num_hmetrics == 0 || num_hmetrics > num_glyphs {
            return bad(format!("numberOfHMetrics {num_hmetrics} is zero or exceeds numGlyphs {num_glyphs}"));
        }
        if hmtx.len() < usize::from(num_hmetrics) * 4 {
            return bad("hmtx table is too short for numberOfHMetrics");
        }

        let entries = usize::from(num_glyphs) + 1;
        if loca.len() < entries * if long_loca { 4 } else { 2 } {
            return bad("loca table is too short for numGlyphs + 1 entries");
        }
        let mut prev = 0usize;
        for i in 0..entries {
            let Some(o) = loca_at(loca, long_loca, i) else {
                return bad("loca table is too short for numGlyphs + 1 entries");
            };
            if o < prev {
                return bad("loca offsets are not non-decreasing");
            }
            prev = o;
        }
        if prev > glyf.len() {
            return bad("loca ends past the end of the glyf table");
        }

        let Some(sub) = select_cmap(cmap) else {
            return bad("no usable Unicode cmap subtable (need format 4 or 12 for platform 0 or 3)");
        };
        Ok(Sfnt {
            head,
            hhea,
            maxp,
            hmtx,
            cmap,
            loca,
            glyf,
            os2,
            post,
            name,
            hinting,
            units_per_em,
            long_loca,
            num_glyphs,
            num_hmetrics,
            sub,
        })
    }

    /// Outline bytes of `gid` (empty for a glyph without outline); `None` if `gid` is out of range.
    fn glyph_data(&self, gid: u16) -> Option<&'a [u8]> {
        let i = usize::from(gid);
        let start = loca_at(self.loca, self.long_loca, i)?;
        let end = loca_at(self.loca, self.long_loca, i + 1)?;
        self.glyf.get(start..end)
    }

    fn advance(&self, gid: u16) -> u32 {
        if gid >= self.num_glyphs {
            return 0;
        }
        let i = gid.min(self.num_hmetrics - 1);
        let adv = be16(self.hmtx, usize::from(i) * 4).unwrap_or(0);
        let u = u32::from(self.units_per_em);
        (u32::from(adv) * 1000 + u / 2) / u
    }

    fn lookup(&self, c: u32) -> u16 {
        let g = match self.sub {
            CmapSub::F4 { off, seg_x2 } => self.lookup4(off, seg_x2, c),
            CmapSub::F12 { off, groups } => self.lookup12(off, groups, c),
        };
        match g {
            Some(g) if g < self.num_glyphs => g,
            _ => 0,
        }
    }

    fn lookup4(&self, off: usize, seg_x2: usize, c: u32) -> Option<u16> {
        let c = u16::try_from(c).ok()?;
        let sub = self.cmap.get(off..)?;
        let segs = seg_x2 / 2;
        let end_at = |i: usize| be16(sub, 14 + 2 * i);
        let (mut lo, mut hi) = (0, segs);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if end_at(mid)? >= c {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        if lo >= segs {
            return None;
        }
        let start = be16(sub, 16 + seg_x2 + 2 * lo)?;
        if c < start {
            return None;
        }
        let delta = be16(sub, 16 + 2 * seg_x2 + 2 * lo)?;
        let range_pos = 16 + 3 * seg_x2 + 2 * lo;
        let range = usize::from(be16(sub, range_pos)?);
        if range == 0 {
            return Some(c.wrapping_add(delta));
        }
        let addr = range_pos.checked_add(range)?.checked_add(2 * usize::from(c - start))?;
        match be16(sub, addr)? {
            0 => None,
            g => Some(g.wrapping_add(delta)),
        }
    }

    fn lookup12(&self, off: usize, groups: usize, c: u32) -> Option<u16> {
        let sub = self.cmap.get(off..)?;
        let end_of = |i: usize| be32(sub, 16 + 12 * i + 4);
        let (mut lo, mut hi) = (0, groups);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if end_of(mid)? >= c {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        if lo >= groups {
            return None;
        }
        let base = 16 + 12 * lo;
        let start = be32(sub, base)?;
        if c < start {
            return None;
        }
        let gid = be32(sub, base + 8)?.checked_add(c - start)?;
        u16::try_from(gid).ok()
    }
}

/// Picks the best Unicode subtable: platform 3 enc 10 format 12, platform 0 format 12, platform 3 enc 1
/// format 4, platform 0 format 4. Only structurally valid subtables are considered.
fn select_cmap(cmap: &[u8]) -> Option<CmapSub> {
    let count = usize::from(be16(cmap, 2)?);
    let mut best: Option<(u8, CmapSub)> = None;
    for i in 0..count {
        let r = 4 + 8 * i;
        let (Some(plat), Some(enc), Some(off)) = (be16(cmap, r), be16(cmap, r + 2), be32(cmap, r + 4)) else {
            break;
        };
        let Ok(off) = usize::try_from(off) else { continue };
        let Some(format) = be16(cmap, off) else { continue };
        let rank = match (plat, enc, format) {
            (3, 10, 12) => 0,
            (0, _, 12) => 1,
            (3, 1, 4) => 2,
            (0, _, 4) => 3,
            _ => continue,
        };
        if best.is_some_and(|(b, _)| b <= rank) {
            continue;
        }
        let sub = if format == 12 {
            let Some(groups) = be32(cmap, off + 12).and_then(|g| usize::try_from(g).ok()) else { continue };
            let fits = groups
                .checked_mul(12)
                .and_then(|n| n.checked_add(16))
                .and_then(|n| n.checked_add(off))
                .is_some_and(|end| end <= cmap.len());
            if !fits {
                continue;
            }
            CmapSub::F12 { off, groups }
        } else {
            let Some(seg_x2) = be16(cmap, off + 6).map(usize::from) else { continue };
            let fits = seg_x2 != 0 && seg_x2 % 2 == 0 && off + 16 + 4 * seg_x2 <= cmap.len();
            if !fits {
                continue;
            }
            CmapSub::F4 { off, seg_x2 }
        };
        best = Some((rank, sub));
    }
    best.map(|(_, s)| s)
}

fn ps_name(name: &[u8]) -> Option<String> {
    let count = usize::from(be16(name, 2)?);
    let storage = usize::from(be16(name, 4)?);
    let keep = |c: &char| c.is_ascii_alphanumeric() || *c == '_' || *c == '-';
    // A font names itself in a handful of records; a hostile one repeats a 64 KiB record 65535 times.
    let mut tried = 0u8;
    for i in 0..count {
        let r = 6 + 12 * i;
        let (Some(plat), Some(id), Some(len), Some(off)) =
            (be16(name, r), be16(name, r + 6), be16(name, r + 8), be16(name, r + 10))
        else {
            break;
        };
        if id != 6 {
            continue;
        }
        tried += 1;
        if tried > 8 {
            break;
        }
        let Some(raw) = storage
            .checked_add(usize::from(off))
            .and_then(|s| bytes_at(name, s, usize::from(len).min(256)))
        else {
            continue;
        };
        let text: String = match plat {
            0 | 3 => char::decode_utf16(
                raw.chunks_exact(2).filter_map(|c| c.try_into().ok().map(u16::from_be_bytes)),
            )
            .filter_map(Result::ok)
            .filter(keep)
            .take(40)
            .collect(),
            1 => raw.iter().map(|&b| char::from(b)).filter(keep).take(40).collect(),
            _ => continue,
        };
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

/// Fully validates `data` as a single TrueType font with `glyf` outlines. Never panics on any input.
pub(crate) fn parse(data: &[u8]) -> Result<FontInfo, Error> {
    let f = Sfnt::new(data)?;
    let upem = f.units_per_em;

    if let Some(os2) = f.os2 {
        let Some(fs_type) = be16(os2, 8) else {
            return bad("OS/2 table is too short to hold fsType");
        };
        if fs_type & 0x0002 != 0 {
            return bad("font licence forbids embedding (OS/2 fsType restricted-licence bit is set)");
        }
        if fs_type & 0x0100 != 0 {
            return bad("font licence forbids subsetting (OS/2 fsType no-subsetting bit is set); pdfgen always subsets");
        }
        if fs_type & 0x0200 != 0 {
            return bad("font licence allows only bitmap embedding (OS/2 fsType bitmap-only bit is set); pdfgen embeds outlines");
        }
    }

    // Typographic metrics from OS/2 when it has usable ones, else hhea.
    let hhea_asc = be16s(f.hhea, 4).unwrap_or(0);
    let hhea_desc = be16s(f.hhea, 6).unwrap_or(0);
    let (asc, desc) = match f.os2.and_then(|t| Some((be16s(t, 68)?, be16s(t, 70)?))) {
        Some((a, d)) if a != 0 || d != 0 => (a, d),
        _ => (hhea_asc, hhea_desc),
    };
    let ascent = scale(i64::from(asc), upem);
    let descent = -scale(i64::from(desc), upem).abs();
    let cap_height = f
        .os2
        .filter(|t| be16(t, 0).is_some_and(|v| v >= 2))
        .and_then(|t| be16s(t, 88))
        .filter(|&c| c > 0)
        .map_or(ascent, |c| scale(i64::from(c), upem));

    let mut bbox = [0i32; 4];
    for (i, b) in bbox.iter_mut().enumerate() {
        *b = scale(i64::from(be16s(f.head, 36 + 2 * i).unwrap_or(0)), upem);
    }

    let (italic_angle, fixed_pitch) = match f.post {
        Some(p) => {
            let fixed = be32(p, 4).map_or(0, |v| i64::from(v as i32));
            let angle = (fixed + 0x8000).div_euclid(0x1_0000);
            (angle as i32, be32(p, 12).is_some_and(|v| v != 0))
        }
        None => (0, false),
    };
    let mut flags = 32;
    if fixed_pitch {
        flags |= 1;
    }
    if italic_angle != 0 {
        flags |= 64;
    }

    Ok(FontInfo {
        ps_name: f.name.and_then(ps_name).unwrap_or_else(|| "Embedded".into()),
        ascent,
        descent,
        cap_height,
        bbox,
        italic_angle,
        stem_v: 80,
        flags,
    })
}

/// Character to glyph lookup and advance widths over validated font bytes. Caches lookups.
pub(crate) struct Glyphs<'a> {
    font: Sfnt<'a>,
    cache: HashMap<char, (u16, u32)>,
}

impl<'a> Glyphs<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self, Error> {
        Ok(Glyphs { font: Sfnt::new(data)?, cache: HashMap::new() })
    }

    /// `(glyph id, advance in 1/1000 em)` for `c`; glyph 0 when the font has no glyph for it.
    pub fn glyph(&mut self, c: char) -> (u16, u32) {
        if let Some(&v) = self.cache.get(&c) {
            return v;
        }
        let gid = self.font.lookup(u32::from(c));
        let v = (gid, self.font.advance(gid));
        self.cache.insert(c, v);
        v
    }

    /// Advance of glyph `gid` in 1/1000 em; 0 when `gid` is out of range.
    pub fn advance(&self, gid: u16) -> u32 {
        self.font.advance(gid)
    }
}

// ---------------------------------------------------------------------------------------------------------
// Subsetting.

const ARG_WORDS: u16 = 0x0001;
const HAVE_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const HAVE_XY_SCALE: u16 = 0x0040;
const HAVE_2X2: u16 = 0x0080;

fn mark(keep: &mut [bool], work: &mut Vec<u16>, gid: u16) -> Result<(), Error> {
    match keep.get_mut(usize::from(gid)) {
        None => bad(format!("glyph id {gid} is out of range")),
        Some(k) => {
            if !*k {
                *k = true;
                work.push(gid);
            }
            Ok(())
        }
    }
}

/// Sum of big-endian 32-bit words, the last partial word zero-padded.
fn checksum(data: &[u8]) -> u32 {
    let mut chunks = data.chunks_exact(4);
    let mut sum = 0u32;
    for c in &mut chunks {
        sum = sum.wrapping_add(u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
    }
    let mut last = [0u8; 4];
    let rest = chunks.remainder();
    last[..rest.len()].copy_from_slice(rest);
    sum.wrapping_add(u32::from_be_bytes(last))
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

/// A TrueType font holding only the glyphs in `gids` (plus glyph 0 and every component of a composite glyph
/// among them), with original glyph ids kept. Tables: `glyf`, `head`, `hhea`, `hmtx`, `loca`, `maxp`, and
/// `cvt `, `fpgm`, `prep` when the font has them. `head`, `hhea`, `maxp` and `hmtx` are cut to the bytes the
/// format defines.
pub(crate) fn subset(data: &[u8], gids: &BTreeSet<u16>) -> Result<Vec<u8>, Error> {
    let font = Sfnt::new(data)?;
    let mut keep = vec![false; usize::from(font.num_glyphs)];
    let mut work = Vec::new();
    mark(&mut keep, &mut work, 0)?;
    for &g in gids {
        mark(&mut keep, &mut work, g)?;
    }
    while let Some(g) = work.pop() {
        let Some(gd) = font.glyph_data(g) else {
            return bad(format!("glyph {g} is outside the glyf table"));
        };
        if gd.is_empty() {
            continue;
        }
        let Some(contours) = be16s(gd, 0).filter(|_| gd.len() >= 10) else {
            return bad(format!("glyph {g} is truncated"));
        };
        if contours >= 0 {
            continue;
        }
        let mut pos = 10usize;
        loop {
            let (Some(flags), Some(comp)) = (be16(gd, pos), be16(gd, pos + 2)) else {
                return bad(format!("composite glyph {g} is truncated"));
            };
            pos += 4 + if flags & ARG_WORDS != 0 { 4 } else { 2 };
            if flags & HAVE_SCALE != 0 {
                pos += 2;
            } else if flags & HAVE_XY_SCALE != 0 {
                pos += 4;
            } else if flags & HAVE_2X2 != 0 {
                pos += 8;
            }
            if pos > gd.len() {
                return bad(format!("composite glyph {g} is truncated"));
            }
            mark(&mut keep, &mut work, comp)?;
            if flags & MORE_COMPONENTS == 0 {
                break;
            }
        }
    }

    let too_big = || Error::BadFont("subset exceeds 4 GiB".into());
    let mut glyf_cap = 0usize;
    for (g, _) in keep.iter().enumerate().filter(|(_, &k)| k) {
        let len = u16::try_from(g).ok().and_then(|g| font.glyph_data(g)).map_or(0, <[u8]>::len);
        glyf_cap = glyf_cap.checked_add(pad4(len)).ok_or_else(too_big)?;
    }
    let mut glyf = Vec::with_capacity(glyf_cap);
    let mut loca = Vec::with_capacity((keep.len() + 1) * 4);
    for (g, &k) in keep.iter().enumerate() {
        loca.extend_from_slice(&u32::try_from(glyf.len()).map_err(|_| too_big())?.to_be_bytes());
        if k {
            if let Some(gd) = u16::try_from(g).ok().and_then(|g| font.glyph_data(g)) {
                glyf.extend_from_slice(gd);
                glyf.resize(pad4(glyf.len()), 0);
            }
        }
    }
    loca.extend_from_slice(&u32::try_from(glyf.len()).map_err(|_| too_big())?.to_be_bytes());

    let mut head = font.head.get(..54).unwrap_or(font.head).to_vec();
    if let Some(s) = head.get_mut(8..12) {
        s.fill(0);
    }
    if let Some(s) = head.get_mut(50..52) {
        s.copy_from_slice(&1u16.to_be_bytes());
    }

    // Only the bytes the format defines: a table-directory entry may claim far more than that, and the
    // same bytes may be claimed by several entries.
    let hhea = font.hhea.get(..36).unwrap_or(font.hhea);
    let maxp = font.maxp.get(..32).unwrap_or(font.maxp);
    let nhm = usize::from(font.num_hmetrics);
    let hmtx_len = 4 * nhm + 2 * usize::from(font.num_glyphs).saturating_sub(nhm);
    let hmtx = font.hmtx.get(..hmtx_len).unwrap_or(font.hmtx);
    // Sorted by tag. The hinting programs are copied when present: the kept glyphs' instructions call into them.
    let mut tables: Vec<(&[u8; 4], &[u8])> = Vec::with_capacity(9);
    if let Some(t) = font.hinting[0] {
        tables.push((b"cvt ", t));
    }
    if let Some(t) = font.hinting[1] {
        tables.push((b"fpgm", t));
    }
    tables.push((b"glyf", &glyf));
    tables.push((b"head", &head));
    tables.push((b"hhea", hhea));
    tables.push((b"hmtx", hmtx));
    tables.push((b"loca", &loca));
    tables.push((b"maxp", maxp));
    if let Some(t) = font.hinting[2] {
        tables.push((b"prep", t));
    }
    let n = tables.len();
    let dir_len = 12 + 16 * n;
    let mut total = dir_len;
    for (_, t) in &tables {
        total = total.checked_add(pad4(t.len())).ok_or_else(too_big)?;
    }
    u32::try_from(total).map_err(|_| too_big())?;

    let entry_selector = (usize::BITS - 1 - n.leading_zeros()) as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = n as u16 * 16 - search_range;

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());
    let mut off = dir_len;
    for (tag, t) in &tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&checksum(t).to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        off += pad4(t.len());
    }
    for (_, t) in &tables {
        out.extend_from_slice(t);
        out.resize(pad4(out.len()), 0);
    }
    Ok(out)
}

/// Deterministic six-letter `A-Z` tag for a subset (derived from the font bytes and glyph set, not random).
pub(crate) fn subset_tag(data: &[u8], gids: &BTreeSet<u16>) -> String {
    const PRIME: u64 = 0x0000_0100_0000_01B3;
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    let mut feed = |b: u8| h = (h ^ u64::from(b)).wrapping_mul(PRIME);
    data.iter().copied().for_each(&mut feed);
    for g in gids {
        g.to_le_bytes().into_iter().for_each(&mut feed);
    }
    (0..6)
        .map(|_| {
            let c = char::from(b'A' + (h % 26) as u8);
            h /= 26;
            c
        })
        .collect()
}

/// A `ToUnicode` CMap stream body mapping each glyph id to its character.
pub(crate) fn to_unicode_cmap(map: &BTreeMap<u16, char>) -> Vec<u8> {
    let mut s = String::with_capacity(400 + map.len() * 20);
    s.push_str(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo\n<< /Registry (Adobe)\n/Ordering (UCS)\n/Supplement 0\n>> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &char)> = map.iter().collect();
    for block in entries.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", block.len());
        for (&gid, &c) in block {
            let mut units = [0u16; 2];
            let _ = write!(s, "<{gid:04X}> <");
            for u in c.encode_utf16(&mut units) {
                let _ = write!(s, "{u:04X}");
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn put32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_be_bytes());
    }

    type Table = ([u8; 4], Vec<u8>);

    fn build_sfnt(tables: &[Table]) -> Vec<u8> {
        let mut out = Vec::new();
        put32(&mut out, 0x0001_0000);
        put16(&mut out, tables.len() as u16);
        out.extend_from_slice(&[0; 6]);
        let mut off = 12 + 16 * tables.len();
        for (tag, t) in tables {
            out.extend_from_slice(tag);
            put32(&mut out, checksum(t));
            put32(&mut out, off as u32);
            put32(&mut out, t.len() as u32);
            off += pad4(t.len());
        }
        for (_, t) in tables {
            out.extend_from_slice(t);
            out.resize(pad4(out.len()), 0);
        }
        out
    }

    fn simple(len: usize, fill: u8) -> Vec<u8> {
        let mut g = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        g.resize(len, fill);
        g
    }

    /// One component: flags, gid, then `extra` bytes of arguments and transform.
    fn component(flags: u16, gid: u16, extra: usize) -> Vec<u8> {
        let mut v = Vec::new();
        put16(&mut v, flags);
        put16(&mut v, gid);
        v.resize(4 + extra, 0x77);
        v
    }

    fn composite(parts: &[Vec<u8>]) -> Vec<u8> {
        let mut g = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        for p in parts {
            g.extend_from_slice(p);
        }
        g
    }

    fn glyphs6() -> Vec<Vec<u8>> {
        vec![
            simple(12, 0xA0),
            simple(12, 0xA1),
            simple(14, 0xA2),
            // gid 2 with word args (more follow), then gid 1 with a scale.
            composite(&[component(0x0021, 2, 4), component(0x0008, 1, 4)]),
            composite(&[component(0x0040, 3, 6)]),
            composite(&[component(0x0081, 1, 12)]),
        ]
    }

    fn f4(segs: &[(u16, u16, u16, u16)], gia: &[u16]) -> Vec<u8> {
        let sc = segs.len();
        let mut v = Vec::new();
        put16(&mut v, 4);
        put16(&mut v, (16 + 8 * sc + 2 * gia.len()) as u16);
        put16(&mut v, 0);
        put16(&mut v, (sc * 2) as u16);
        v.extend_from_slice(&[0; 6]);
        for s in segs {
            put16(&mut v, s.1);
        }
        put16(&mut v, 0);
        for s in segs {
            put16(&mut v, s.0);
        }
        for s in segs {
            put16(&mut v, s.2);
        }
        for s in segs {
            put16(&mut v, s.3);
        }
        for &g in gia {
            put16(&mut v, g);
        }
        v
    }

    fn f4_default() -> Vec<u8> {
        f4(
            &[(0x41, 0x42, 1u16.wrapping_sub(0x41), 0), (0x61, 0x61, 0, 4), (0xFFFF, 0xFFFF, 1, 0)],
            &[3],
        )
    }

    fn f12(groups: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut v = Vec::new();
        put16(&mut v, 12);
        put16(&mut v, 0);
        put32(&mut v, 16 + 12 * groups.len() as u32);
        put32(&mut v, 0);
        put32(&mut v, groups.len() as u32);
        for g in groups {
            put32(&mut v, g.0);
            put32(&mut v, g.1);
            put32(&mut v, g.2);
        }
        v
    }

    fn cmap_table(subs: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
        let mut v = Vec::new();
        put16(&mut v, 0);
        put16(&mut v, subs.len() as u16);
        let mut off = 4 + 8 * subs.len();
        for (p, e, s) in subs {
            put16(&mut v, *p);
            put16(&mut v, *e);
            put32(&mut v, off as u32);
            off += s.len();
        }
        for (_, _, s) in subs {
            v.extend_from_slice(s);
        }
        v
    }

    struct Spec {
        upem: u16,
        long_loca: bool,
        glyphs: Vec<Vec<u8>>,
        nhm: u16,
        cmap: Vec<u8>,
        extra: Vec<Table>,
    }

    impl Spec {
        fn base() -> Spec {
            Spec {
                upem: 1000,
                long_loca: false,
                glyphs: glyphs6(),
                nhm: 3,
                cmap: cmap_table(&[(3, 1, f4_default())]),
                extra: Vec::new(),
            }
        }

        fn tables(&self) -> Vec<Table> {
            let n = self.glyphs.len() as u16;
            let mut head = vec![0u8; 54];
            head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
            head[8..12].copy_from_slice(&0xDEAD_BEEFu32.to_be_bytes());
            head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
            head[18..20].copy_from_slice(&self.upem.to_be_bytes());
            for (i, v) in [-100i16, -200, 900, 1100].iter().enumerate() {
                head[36 + 2 * i..38 + 2 * i].copy_from_slice(&v.to_be_bytes());
            }
            head[50..52].copy_from_slice(&u16::from(self.long_loca).to_be_bytes());
            let mut hhea = vec![0u8; 36];
            hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
            hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
            hhea[34..36].copy_from_slice(&self.nhm.to_be_bytes());
            let mut maxp = vec![0u8; 32];
            maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
            maxp[4..6].copy_from_slice(&n.to_be_bytes());
            let mut hmtx = Vec::new();
            for i in 0..self.nhm {
                put16(&mut hmtx, 500 + 100 * i);
                put16(&mut hmtx, 0);
            }
            for _ in self.nhm..n {
                put16(&mut hmtx, 0);
            }
            let (mut glyf, mut loca) = (Vec::new(), Vec::new());
            for g in &self.glyphs {
                if self.long_loca {
                    put32(&mut loca, glyf.len() as u32);
                } else {
                    put16(&mut loca, (glyf.len() / 2) as u16);
                }
                glyf.extend_from_slice(g);
            }
            if self.long_loca {
                put32(&mut loca, glyf.len() as u32);
            } else {
                put16(&mut loca, (glyf.len() / 2) as u16);
            }
            let mut t: Vec<Table> = vec![
                (*b"cmap", self.cmap.clone()),
                (*b"glyf", glyf),
                (*b"head", head),
                (*b"hhea", hhea),
                (*b"hmtx", hmtx),
                (*b"loca", loca),
                (*b"maxp", maxp),
            ];
            t.extend(self.extra.iter().cloned());
            t
        }

        fn bytes(&self) -> Vec<u8> {
            build_sfnt(&self.tables())
        }
    }

    fn err_msg(r: Result<FontInfo, Error>) -> String {
        match r {
            Err(Error::BadFont(m)) => m,
            other => panic!("expected BadFont, got {other:?}"),
        }
    }

    fn modified(f: impl FnOnce(&mut Vec<Table>)) -> Result<FontInfo, Error> {
        let mut t = Spec::base().tables();
        f(&mut t);
        parse(&build_sfnt(&t))
    }

    fn table_mut<'a>(t: &'a mut [Table], tag: &[u8; 4]) -> &'a mut Vec<u8> {
        &mut t.iter_mut().find(|(g, _)| g == tag).unwrap().1
    }

    #[test]
    fn reader_is_bounds_checked() {
        let d = [1u8, 2, 3, 4, 5];
        assert_eq!(be16(&d, 0), Some(0x0102));
        assert_eq!(be16(&d, 3), Some(0x0405));
        assert_eq!(be16(&d, 4), None);
        assert_eq!(be16(&d, usize::MAX), None);
        assert_eq!(be32(&d, 1), Some(0x0203_0405));
        assert_eq!(be32(&d, 2), None);
        assert_eq!(bytes_at(&d, 5, 0), Some(&[][..]));
        assert_eq!(bytes_at(&d, 6, 0), None);
        assert_eq!(bytes_at(&d, 1, usize::MAX), None);
        assert_eq!(be16s(&[0xFF, 0xFE], 0), Some(-2));
    }

    #[test]
    fn parses_base_font() {
        let info = parse(&Spec::base().bytes()).unwrap();
        assert_eq!(info.ps_name, "Embedded");
        assert_eq!((info.ascent, info.descent, info.cap_height), (800, -200, 800));
        assert_eq!(info.bbox, [-100, -200, 900, 1100]);
        assert_eq!((info.italic_angle, info.stem_v, info.flags), (0, 80, 32));
        let mut s = Spec::base();
        s.long_loca = true;
        s.upem = 2048;
        let info = parse(&s.bytes()).unwrap();
        assert_eq!(info.ascent, 391); // 800 * 1000 / 2048 = 390.6
        assert_eq!(info.bbox[0], -49); // -48.83
    }

    #[test]
    fn rejects_bad_fonts() {
        assert!(err_msg(parse(&[])).contains("too short"));
        assert!(err_msg(parse(&vec![0; MAX_FONT_BYTES + 1])).contains("limit"));
        assert!(err_msg(parse(b"ttcf\0\x01\0\0\0\0\0\0")).contains("collections"));
        assert!(err_msg(parse(b"OTTO\0\0\0\0\0\0\0\0")).contains("CFF"));
        assert!(err_msg(parse(b"wOFF\0\0\0\0\0\0\0\0")).contains("not a TrueType"));
        let mut ok = Spec::base().bytes();
        ok[0..4].copy_from_slice(b"true");
        parse(&ok).unwrap();
        assert!(err_msg(modified(|t| t.push((*b"fvar", vec![0; 16])))).contains("variable"));
        for tag in [b"head", b"hhea", b"maxp", b"hmtx", b"cmap", b"loca", b"glyf"] {
            let m = err_msg(modified(|t| t.retain(|(g, _)| g != tag)));
            assert!(m.contains(std::str::from_utf8(tag).unwrap()), "{m}");
        }
        assert!(err_msg(modified(|t| table_mut(t, b"head")[12] = 0)).contains("magic"));
        assert!(err_msg(modified(|t| table_mut(t, b"head")[18..20].copy_from_slice(&15u16.to_be_bytes())))
            .contains("unitsPerEm"));
        assert!(err_msg(modified(|t| table_mut(t, b"head")[18..20].copy_from_slice(&16385u16.to_be_bytes())))
            .contains("unitsPerEm"));
        assert!(err_msg(modified(|t| table_mut(t, b"head")[50..52].copy_from_slice(&2u16.to_be_bytes())))
            .contains("indexToLocFormat"));
        assert!(err_msg(modified(|t| table_mut(t, b"maxp")[4..6].fill(0))).contains("numGlyphs"));
        assert!(err_msg(modified(|t| table_mut(t, b"hhea")[34..36].fill(0))).contains("numberOfHMetrics"));
        assert!(err_msg(modified(|t| table_mut(t, b"hhea")[34..36].copy_from_slice(&7u16.to_be_bytes())))
            .contains("numberOfHMetrics"));
        assert!(err_msg(modified(|t| table_mut(t, b"hmtx").truncate(8))).contains("hmtx"));
        assert!(err_msg(modified(|t| table_mut(t, b"loca").truncate(10))).contains("loca"));
        // Decreasing offsets.
        assert!(err_msg(modified(|t| table_mut(t, b"loca")[4..6].copy_from_slice(&0x7000u16.to_be_bytes())))
            .contains("non-decreasing"));
        // Ends past glyf.
        assert!(err_msg(modified(|t| {
            let l = table_mut(t, b"loca");
            let n = l.len();
            l[n - 2..].copy_from_slice(&0x7000u16.to_be_bytes());
        }))
        .contains("past the end"));
        assert!(err_msg(modified(|t| *table_mut(t, b"cmap") = cmap_table(&[(1, 0, f4_default())])))
            .contains("cmap"));
    }

    #[test]
    fn rejects_table_past_end_and_truncation() {
        let mut bytes = Spec::base().bytes();
        let n = bytes.len();
        bytes.truncate(n - 8);
        assert!(err_msg(parse(&bytes)).contains("extends past"));
        let bytes = Spec::base().bytes();
        for len in 0..bytes.len() {
            // No panic on any prefix; most are errors.
            let _ = parse(&bytes[..len]);
            let _ = Glyphs::new(&bytes[..len]).map(|mut g| g.glyph('A'));
            let _ = subset(&bytes[..len], &BTreeSet::from([3]));
        }
    }

    #[test]
    fn rejects_restricted_licence_and_reads_os2_post_name() {
        let mut os2 = vec![0u8; 96];
        os2[0..2].copy_from_slice(&3u16.to_be_bytes());
        os2[8..10].copy_from_slice(&2u16.to_be_bytes());
        let m = err_msg(modified(|t| t.push((*b"OS/2", os2.clone()))));
        assert!(m.contains("embedding"), "{m}");

        os2[8..10].copy_from_slice(&8u16.to_be_bytes());
        os2[68..70].copy_from_slice(&700i16.to_be_bytes());
        os2[70..72].copy_from_slice(&(-300i16).to_be_bytes());
        os2[88..90].copy_from_slice(&650i16.to_be_bytes());
        let mut post = vec![0u8; 32];
        post[4..8].copy_from_slice(&(-(12i32 << 16) - 0x4000).to_be_bytes()); // -12.25 -> -12
        post[12..16].copy_from_slice(&1u32.to_be_bytes());
        let mut name = vec![0, 0, 0, 2, 0, 30];
        let utf16: Vec<u8> = "Test-Font_1 é".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let records = [(3u16, 1u16, 0usize, utf16.len()), (1, 0, utf16.len(), 4)];
        for (plat, enc, off, len) in records {
            for v in [plat, enc, 0x409, 6, len as u16, off as u16] {
                put16(&mut name, v);
            }
        }
        name.resize(30, 0);
        name.extend_from_slice(&utf16);
        name.extend_from_slice(b"Mac1");
        let info = modified(|t| {
            t.push((*b"OS/2", os2.clone()));
            t.push((*b"post", post.clone()));
            t.push((*b"name", name.clone()));
        })
        .unwrap();
        assert_eq!((info.ascent, info.descent, info.cap_height), (700, -300, 650));
        assert_eq!(info.italic_angle, -12);
        assert_eq!(info.flags, 32 | 1 | 64);
        assert_eq!(info.ps_name, "Test-Font_1");

        // Platform 3 only, with a long name.
        let long: Vec<u8> = "a".repeat(50).encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut name = vec![0, 0, 0, 1, 0, 18];
        for v in [3u16, 1, 0x409, 6, long.len() as u16, 0] {
            put16(&mut name, v);
        }
        name.extend_from_slice(&long);
        let info = modified(|t| t.push((*b"name", name.clone()))).unwrap();
        assert_eq!(info.ps_name, "a".repeat(40));
        // OS/2 version < 2: cap height falls back to ascent.
        os2[0..2].copy_from_slice(&1u16.to_be_bytes());
        let info = modified(|t| t.push((*b"OS/2", os2.clone()))).unwrap();
        assert_eq!(info.cap_height, 700);
    }

    #[test]
    fn cmap_format4_lookups() {
        let bytes = Spec::base().bytes();
        let mut g = Glyphs::new(&bytes).unwrap();
        assert_eq!(g.glyph('A'), (1, 600));
        assert_eq!(g.glyph('B'), (2, 700));
        assert_eq!(g.glyph('a'), (3, 700)); // via idRangeOffset + glyphIdArray; hmtx repeats the last advance
        assert_eq!(g.glyph('A'), (1, 600)); // cached
        for c in ['b', 'C', '\u{FFFF}', '\u{10000}', '\0', '\u{1F600}'] {
            assert_eq!(g.glyph(c).0, 0, "{c:?}");
        }
        assert_eq!(g.advance(0), 500);
        assert_eq!(g.advance(5), 700);
        assert_eq!(g.advance(6), 0);
        assert_eq!(g.advance(u16::MAX), 0);
    }

    #[test]
    fn cmap_format4_hostile_ranges_are_safe() {
        // idRangeOffset points far outside the table.
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(3, 1, f4(&[(0x41, 0x42, 0, 0x7000), (0xFFFF, 0xFFFF, 1, 0xFFFF)], &[]))]);
        let bytes = s.bytes();
        let mut g = Glyphs::new(&bytes).unwrap();
        assert_eq!(g.glyph('A').0, 0);
        assert_eq!(g.glyph('\u{FFFF}').0, 0);
        // Mapped gid >= numGlyphs becomes 0; glyph array entry 0 stays unmapped.
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(0, 3, f4(&[(0x41, 0x43, 0, 4), (0xFFFF, 0xFFFF, 1, 0)], &[9, 0, 2]))]);
        let bytes = s.bytes();
        let mut g = Glyphs::new(&bytes).unwrap();
        assert_eq!(g.glyph('A').0, 0);
        assert_eq!(g.glyph('B').0, 0);
        assert_eq!(g.glyph('C').0, 2);
        // Zero segments are not a usable subtable.
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(3, 1, f4(&[], &[]))]);
        assert!(err_msg(parse(&s.bytes())).contains("cmap"));
    }

    #[test]
    fn cmap_format12_lookups_and_priority() {
        let groups = [(0x41, 0x42, 1), (0x1F600, 0x1F601, 4), (0x1F610, 0x1F610, 99), (0x2000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0)];
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(3, 10, f12(&groups))]);
        let bytes = s.bytes();
        let mut g = Glyphs::new(&bytes).unwrap();
        assert_eq!(g.glyph('A').0, 1);
        assert_eq!(g.glyph('B').0, 2);
        assert_eq!(g.glyph('\u{1F600}').0, 4);
        assert_eq!(g.glyph('\u{1F601}').0, 5);
        assert_eq!(g.glyph('\u{1F610}').0, 0); // gid 99 >= numGlyphs
        assert_eq!(g.glyph('C').0, 0);
        assert_eq!(g.glyph('\u{10FFFF}').0, 0);

        // Format 12 under (3,10) beats format 4 under (3,1), whatever the record order.
        for order in [0, 1] {
            let a = (3, 1, f4_default());
            let b = (3, 10, f12(&[(0x41, 0x41, 5)]));
            let mut s = Spec::base();
            s.cmap = cmap_table(&if order == 0 { [a, b] } else { [b, a] });
            let bytes = s.bytes();
            let mut g = Glyphs::new(&bytes).unwrap();
            assert_eq!(g.glyph('A').0, 5);
        }
        // Platform 0 format 12 beats platform 3 format 4.
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(3, 1, f4_default()), (0, 4, f12(&[(0x41, 0x41, 4)]))]);
        let bytes = s.bytes();
        assert_eq!(Glyphs::new(&bytes).unwrap().glyph('A').0, 4);
        // A group count larger than the table is skipped, falling back to format 4.
        let mut bad12 = f12(&[(0x41, 0x41, 5)]);
        bad12[12..16].copy_from_slice(&1_000_000u32.to_be_bytes());
        let mut s = Spec::base();
        s.cmap = cmap_table(&[(3, 10, bad12), (3, 1, f4_default())]);
        let bytes = s.bytes();
        assert_eq!(Glyphs::new(&bytes).unwrap().glyph('A').0, 1);
    }

    /// `(tag, offset, length)` for each table of a subset, checking directory invariants.
    fn check_sfnt(out: &[u8]) -> Vec<([u8; 4], usize, usize)> {
        assert_eq!(&out[0..4], &[0, 1, 0, 0]);
        let n = be16(out, 4).unwrap() as usize;
        assert_eq!(n, 6);
        assert_eq!(be16(out, 6), Some(64));
        assert_eq!(be16(out, 8), Some(2));
        assert_eq!(be16(out, 10), Some(32));
        assert_eq!(out.len() % 4, 0);
        let mut res = Vec::new();
        let mut prev = [0u8; 4];
        for i in 0..n {
            let r = 12 + 16 * i;
            let tag: [u8; 4] = out[r..r + 4].try_into().unwrap();
            assert!(prev < tag, "tables sorted");
            prev = tag;
            let (sum, off, len) = (be32(out, r + 4).unwrap(), be32(out, r + 8).unwrap() as usize, be32(out, r + 12).unwrap() as usize);
            assert_eq!(off % 4, 0, "{tag:?} aligned");
            assert_eq!(checksum(&out[off..off + pad4(len)]), sum, "{tag:?} checksum");
            res.push((tag, off, len));
        }
        res
    }

    fn tbl<'a>(out: &'a [u8], t: &[([u8; 4], usize, usize)], tag: &[u8; 4]) -> &'a [u8] {
        let &(_, off, len) = t.iter().find(|(g, ..)| g == tag).unwrap();
        &out[off..off + len]
    }

    fn kept(out: &[u8]) -> Vec<u16> {
        let t = check_sfnt(out);
        let loca = tbl(out, &t, b"loca");
        let n = loca.len() / 4;
        (0..n - 1)
            .filter(|&i| be32(loca, 4 * i) != be32(loca, 4 * i + 4))
            .map(|i| i as u16)
            .collect()
    }

    #[test]
    fn subset_closure_and_layout() {
        for long in [false, true] {
            let mut s = Spec::base();
            s.long_loca = long;
            let font = s.bytes();
            // Composite 3 pulls in 2 and 1 (second component, scale form).
            let out = subset(&font, &BTreeSet::from([3])).unwrap();
            assert_eq!(kept(&out), vec![0, 1, 2, 3]);
            let t = check_sfnt(&out);
            let loca = tbl(&out, &t, b"loca");
            assert_eq!(loca.len(), 7 * 4);
            let glyf = tbl(&out, &t, b"glyf");
            assert_eq!(glyf.len(), 12 + 12 + 16 + 28); // 14 -> 16, 26 -> 28
            assert_eq!(be32(loca, 24), Some(glyf.len() as u32));
            for i in 0..7 {
                assert_eq!(be32(loca, 4 * i).unwrap() % 4, 0);
            }
            // Copied bytes are intact; gid 4 and 5 are empty.
            assert_eq!(&glyf[12..24], &simple(12, 0xA1)[..]);
            assert_eq!(be32(loca, 16), be32(loca, 20));
            let head = tbl(&out, &t, b"head");
            assert_eq!(be32(head, 8), Some(0));
            assert_eq!(be16(head, 50), Some(1));
            assert_eq!(be32(head, 12), Some(0x5F0F_3CF5));
            assert_eq!(tbl(&out, &t, b"maxp").len(), 32);
            assert_eq!(tbl(&out, &t, b"hmtx").len(), 18);
            assert_eq!(tbl(&out, &t, b"hhea").len(), 36);

            // Chain 4 -> 3 -> 2, 1; plus nothing else.
            assert_eq!(kept(&subset(&font, &BTreeSet::from([4])).unwrap()), vec![0, 1, 2, 3, 4]);
            // 2x2 composite 5 -> 1.
            assert_eq!(kept(&subset(&font, &BTreeSet::from([5])).unwrap()), vec![0, 1, 5]);
            // Plain glyph, and glyph 0 is always kept.
            assert_eq!(kept(&subset(&font, &BTreeSet::from([2])).unwrap()), vec![0, 2]);
            assert_eq!(kept(&subset(&font, &BTreeSet::new()).unwrap()), vec![0]);
        }
    }

    #[test]
    fn subset_rejects_bad_components() {
        let font_with = |g: Vec<u8>| {
            let mut s = Spec::base();
            s.glyphs[3] = g;
            s.bytes()
        };
        let set = BTreeSet::from([3]);
        // Component gid out of range.
        let f = font_with(composite(&[component(0x0000, 99, 2)]));
        assert!(matches!(subset(&f, &set), Err(Error::BadFont(_))));
        // MORE_COMPONENTS but nothing follows.
        let f = font_with(composite(&[component(0x0020, 1, 2)]));
        assert!(matches!(subset(&f, &set), Err(Error::BadFont(_))));
        // Arguments cut short.
        let mut g = composite(&[component(0x0001, 1, 2)]);
        g.resize(g.len(), 0);
        let f = font_with(g);
        assert!(matches!(subset(&f, &set), Err(Error::BadFont(_))));
        // Truncated glyph header.
        let f = font_with(vec![0xFF, 0xFF, 0, 0]);
        assert!(matches!(subset(&f, &set), Err(Error::BadFont(_))));
        // Requested gid out of range.
        let f = Spec::base().bytes();
        assert!(matches!(subset(&f, &BTreeSet::from([6])), Err(Error::BadFont(_))));
        // Self-referencing composite terminates.
        let f = font_with(composite(&[component(0x0000, 3, 2)]));
        assert_eq!(kept(&subset(&f, &set).unwrap()), vec![0, 3]);
    }

    #[test]
    fn tag_is_deterministic() {
        let font = Spec::base().bytes();
        let a = BTreeSet::from([1, 2, 3]);
        let t = subset_tag(&font, &a);
        assert_eq!(t.len(), 6);
        assert!(t.bytes().all(|b| b.is_ascii_uppercase()));
        assert_eq!(t, subset_tag(&font, &a));
        assert_ne!(t, subset_tag(&font, &BTreeSet::from([1, 2, 4])));
        let mut other = font.clone();
        other[100] ^= 1;
        assert_ne!(t, subset_tag(&other, &a));
        assert_eq!(subset_tag(&[], &BTreeSet::new()).len(), 6);
    }

    #[test]
    fn to_unicode_output() {
        let map = BTreeMap::from([(2u16, '\u{1F600}'), (1, 'A'), (300, 'é')]);
        let s = String::from_utf8(to_unicode_cmap(&map)).unwrap();
        assert!(s.starts_with("/CIDInit /ProcSet findresource begin\n"));
        assert!(s.contains("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n"));
        assert!(s.contains("3 beginbfchar\n<0001> <0041>\n<0002> <D83DDE00>\n<012C> <00E9>\nendbfchar\n"));
        assert!(s.ends_with("end\nend\n"));
        assert_eq!(s, String::from_utf8(to_unicode_cmap(&map)).unwrap());

        let big: BTreeMap<u16, char> = (1..=250u16).map(|g| (g, 'x')).collect();
        let s = String::from_utf8(to_unicode_cmap(&big)).unwrap();
        assert_eq!(s.matches("100 beginbfchar").count(), 2);
        assert_eq!(s.matches("50 beginbfchar").count(), 1);
        assert_eq!(s.matches("endbfchar").count(), 3);
        let empty = String::from_utf8(to_unicode_cmap(&BTreeMap::new())).unwrap();
        assert!(!empty.contains("beginbfchar") && empty.contains("endcmap"));
    }

    #[test]
    fn checksum_pads_partial_word() {
        assert_eq!(checksum(&[1, 2, 3, 4, 5]), 0x0102_0304 + 0x0500_0000);
        assert_eq!(checksum(&[0xFF; 8]), 0xFFFF_FFFFu32.wrapping_mul(2));
        assert_eq!(checksum(&[]), 0);
    }
}
