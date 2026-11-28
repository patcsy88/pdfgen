//! Custom TrueType font support, through the public API only.
//!
//! `FontSpec::build` writes a small valid TrueType font in memory (tables `head`, `hhea`, `maxp`, `hmtx`,
//! `cmap`, `loca`, `glyf`, optionally `OS/2`, `name`, `post` and raw extra tables) with correct table
//! checksums and sfnt header fields. Tests then render documents and look inside the PDF: the embedded
//! `FontFile2` and `ToUnicode` streams are inflated here and checked on their own. The only font file in the
//! repository is the default font, written by this builder to `ffi/tests/fixtures/pdfgen-test.ttf` for the
//! wrapper tests (see `wrapper_fixture_font_is_up_to_date`).

use lopdf::Object;
use pdfgen_core::{Document, Error, Font, FontId, FontRef};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

// ---------------------------------------------------------------------------------------------------------
// Synthetic font builder
// ---------------------------------------------------------------------------------------------------------

/// Glyph ids of the default font.
const G_NOTDEF: u16 = 0;
const G_A: u16 = 1;
const G_B: u16 = 2;
const G_C: u16 = 3;
/// Narrow glyph, advance 100.
const G_NARROW: u16 = 4;
/// Wide glyph, advance 1000.
const G_WIDE: u16 = 5;
const G_CYRILLIC: u16 = 6;
const G_CJK: u16 = 7;
const G_ASTRAL: u16 = 8;
/// Composite glyph made of `G_A` and `G_B`.
const G_COMPOSITE: u16 = 9;
/// Space: advance, no outline.
const G_SPACE: u16 = 10;
const G_D: u16 = 11;
const G_E: u16 = 12;

const CYRILLIC: char = '\u{416}'; // Ж
const CJK: char = '\u{4E2D}'; // 中
const ASTRAL: char = '\u{1F600}'; // 😀
const COMPOSITE: char = '\u{C4}'; // Ä

/// Characters the default font maps, one glyph each, plus an astral one (format 12 only).
const MAPPED_TEXT: &str = "A\u{416}\u{4E2D}\u{1F600}\u{C4}";

const PS_NAME: &str = "PdfgenTest-Regular";

#[derive(Clone, Copy, PartialEq, Debug)]
enum CmapFormat {
    Format4,
    Format12,
}

/// Outline of a glyph, in 1/1000 em (scaled to the font's unitsPerEm when written).
#[derive(Clone)]
enum Shape {
    Empty,
    Rect { x0: i16, y0: i16, x1: i16, y1: i16 },
    /// Component glyph ids.
    Composite(Vec<u16>),
}

#[derive(Clone)]
struct GlyphSpec {
    /// Advance in 1/1000 em.
    advance: i32,
    shape: Shape,
}

#[derive(Clone)]
struct FontSpec {
    glyphs: Vec<GlyphSpec>,
    /// `(code point, glyph id)`. Format 4 can only hold the BMP ones; the others are dropped.
    cmap: Vec<(u32, u16)>,
    cmap_format: CmapFormat,
    long_loca: bool,
    units_per_em: u16,
    /// `Some` writes an `OS/2` table with this `fsType`.
    fs_type: Option<u16>,
    /// `Some` writes a `name` table with this PostScript name (id 6).
    ps_name: Option<String>,
    post: bool,
    /// `numberOfHMetrics`; glyphs from this index on only have a left side bearing in `hmtx`.
    h_metrics: Option<usize>,
    extra: Vec<([u8; 4], Vec<u8>)>,
    omit: Vec<[u8; 4]>,
    scaler: u32,
    /// `hhea` ascender and descender, in 1/1000 em.
    hhea_metrics: (i32, i32),
    /// `OS/2` sTypoAscender and sTypoDescender, in 1/1000 em.
    typo_metrics: (i32, i32),
    /// `OS/2` sCapHeight, in 1/1000 em.
    cap_height: i32,
    /// `OS/2` version. The table is always 96 bytes long, so version 1 only changes what a reader may trust.
    os2_version: u16,
    /// `post` italicAngle as the raw 16.16 fixed-point value.
    italic_fixed: i32,
    /// `post` isFixedPitch.
    fixed_pitch: u32,
}

fn rect(advance: i16, gid: i16) -> GlyphSpec {
    GlyphSpec {
        advance: advance as i32,
        shape: Shape::Rect { x0: advance / 10, y0: 0, x1: advance - advance / 10, y1: 600 + 10 * gid },
    }
}

impl FontSpec {
    fn new() -> FontSpec {
        let glyphs = vec![
            rect(500, 0),
            rect(600, 1),
            rect(650, 2),
            rect(700, 3),
            rect(100, 4),
            rect(1000, 5),
            rect(800, 6),
            rect(1000, 7),
            rect(900, 8),
            GlyphSpec { advance: 600, shape: Shape::Composite(vec![G_A, G_B]) },
            GlyphSpec { advance: 300, shape: Shape::Empty },
            rect(600, 11),
            rect(600, 12),
        ];
        let cmap = vec![
            (' ' as u32, G_SPACE),
            ('A' as u32, G_A),
            ('B' as u32, G_B),
            ('C' as u32, G_C),
            ('D' as u32, G_D),
            ('E' as u32, G_E),
            ('W' as u32, G_WIDE),
            ('i' as u32, G_NARROW),
            (COMPOSITE as u32, G_COMPOSITE),
            (CYRILLIC as u32, G_CYRILLIC),
            (CJK as u32, G_CJK),
            (ASTRAL as u32, G_ASTRAL),
        ];
        FontSpec {
            glyphs,
            cmap,
            cmap_format: CmapFormat::Format12,
            long_loca: false,
            units_per_em: 1000,
            fs_type: Some(0),
            ps_name: Some(PS_NAME.to_string()),
            post: true,
            h_metrics: None,
            extra: Vec::new(),
            omit: Vec::new(),
            scaler: 0x0001_0000,
            hhea_metrics: (800, -200),
            typo_metrics: (800, -200),
            cap_height: 700,
            os2_version: 3,
            italic_fixed: 0,
            fixed_pitch: 0,
        }
    }

    /// Only the required tables.
    fn minimal() -> FontSpec {
        FontSpec { fs_type: None, ps_name: None, post: false, ..FontSpec::new() }
    }

    /// Value in font units.
    fn units(&self, v: i32) -> i32 {
        (v as f64 * self.units_per_em as f64 / 1000.0).round() as i32
    }

    fn effective_cmap(&self) -> Vec<(u32, u16)> {
        let mut m: Vec<(u32, u16)> = self
            .cmap
            .iter()
            .copied()
            .filter(|&(cp, _)| self.cmap_format == CmapFormat::Format12 || cp <= 0xFFFE)
            .collect();
        m.sort();
        m.dedup_by_key(|e| e.0);
        m
    }

    /// Glyph id the font maps `c` to, 0 when unmapped.
    fn gid_of(&self, c: char) -> u16 {
        self.effective_cmap().iter().find(|e| e.0 == c as u32).map_or(0, |e| e.1)
    }

    fn glyph_bytes(&self, g: &GlyphSpec) -> Vec<u8> {
        let mut b = Vec::new();
        match &g.shape {
            Shape::Empty => return b,
            Shape::Rect { x0, y0, x1, y1 } => {
                let (x0, y0, x1, y1) =
                    (self.units(*x0 as i32), self.units(*y0 as i32), self.units(*x1 as i32), self.units(*y1 as i32));
                p16s(&mut b, 1);
                for v in [x0, y0, x1, y1] {
                    p16s(&mut b, v as i16);
                }
                p16(&mut b, 3); // endPtsOfContours
                p16(&mut b, 0); // instructionLength
                b.extend_from_slice(&[1, 1, 1, 1]); // on-curve, 16-bit deltas
                for dx in [x0, x1 - x0, 0, x0 - x1] {
                    p16s(&mut b, dx as i16);
                }
                for dy in [y0, 0, y1 - y0, 0] {
                    p16s(&mut b, dy as i16);
                }
            }
            Shape::Composite(parts) => {
                p16s(&mut b, -1);
                for v in [0, 0, self.units(g.advance), self.units(700)] {
                    p16s(&mut b, v as i16);
                }
                for (i, part) in parts.iter().enumerate() {
                    let more = if i + 1 < parts.len() { 0x0020 } else { 0 };
                    p16(&mut b, 0x0003 | more); // ARG_1_AND_2_ARE_WORDS | ARGS_ARE_XY_VALUES
                    p16(&mut b, *part);
                    p16s(&mut b, self.units(50 * i as i32) as i16);
                    p16s(&mut b, 0);
                }
            }
        }
        while b.len() % 4 != 0 {
            b.push(0);
        }
        b
    }

    fn cmap_table(&self) -> Vec<u8> {
        let entries = self.effective_cmap();
        let (platform_enc, sub) = match self.cmap_format {
            CmapFormat::Format4 => (1u16, cmap_format4(&entries)),
            CmapFormat::Format12 => (10u16, cmap_format12(&entries)),
        };
        let mut t = Vec::new();
        p16(&mut t, 0);
        p16(&mut t, 1);
        p16(&mut t, 3);
        p16(&mut t, platform_enc);
        p32(&mut t, 12);
        t.extend_from_slice(&sub);
        t
    }

    fn name_table(&self, ps: &str) -> Vec<u8> {
        let utf16 = |s: &str| s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect::<Vec<u8>>();
        let recs = [(1u16, utf16("PdfgenTest")), (6u16, utf16(ps))];
        let mut t = Vec::new();
        p16(&mut t, 0);
        p16(&mut t, recs.len() as u16);
        p16(&mut t, 6 + 12 * recs.len() as u16);
        let mut off = 0u16;
        for (id, s) in &recs {
            p16(&mut t, 3);
            p16(&mut t, 1);
            p16(&mut t, 0x409);
            p16(&mut t, *id);
            p16(&mut t, s.len() as u16);
            p16(&mut t, off);
            off += s.len() as u16;
        }
        for (_, s) in &recs {
            t.extend_from_slice(s);
        }
        t
    }

    fn os2_table(&self, fs_type: u16) -> Vec<u8> {
        let mut t = Vec::new();
        p16(&mut t, self.os2_version);
        p16s(&mut t, self.units(500) as i16); // xAvgCharWidth
        p16(&mut t, 400);
        p16(&mut t, 5);
        p16(&mut t, fs_type);
        for _ in 0..10 {
            p16s(&mut t, 0); // subscript/superscript/strikeout metrics
        }
        p16s(&mut t, 0); // sFamilyClass
        t.extend_from_slice(&[0; 10]); // panose
        for _ in 0..4 {
            p32(&mut t, 0); // ulUnicodeRange
        }
        t.extend_from_slice(b"TEST");
        p16(&mut t, 0x40); // fsSelection: regular
        p16(&mut t, 0x20);
        p16(&mut t, 0xFFFF);
        p16s(&mut t, self.units(self.typo_metrics.0) as i16);
        p16s(&mut t, self.units(self.typo_metrics.1) as i16);
        p16s(&mut t, 0);
        p16(&mut t, self.units(800) as u16);
        p16(&mut t, self.units(200) as u16);
        p32(&mut t, 1);
        p32(&mut t, 0);
        p16s(&mut t, self.units(500) as i16); // sxHeight
        p16s(&mut t, self.units(self.cap_height) as i16); // sCapHeight
        p16(&mut t, 0);
        p16(&mut t, 0x20);
        p16(&mut t, 0);
        assert_eq!(t.len(), 96);
        t
    }

    /// The font file.
    fn build(&self) -> Vec<u8> {
        let n = self.glyphs.len();
        let mut glyf = Vec::new();
        let mut offsets = vec![0u32];
        let (mut bx0, mut by0, mut bx1, mut by1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for g in &self.glyphs {
            glyf.extend_from_slice(&self.glyph_bytes(g));
            offsets.push(glyf.len() as u32);
            if let Shape::Rect { x0, y0, x1, y1 } = g.shape {
                bx0 = bx0.min(self.units(x0 as i32));
                by0 = by0.min(self.units(y0 as i32));
                bx1 = bx1.max(self.units(x1 as i32));
                by1 = by1.max(self.units(y1 as i32));
            }
        }
        if bx0 > bx1 {
            (bx0, by0, bx1, by1) = (0, 0, 0, 0);
        }
        let mut loca = Vec::new();
        for o in &offsets {
            if self.long_loca {
                p32(&mut loca, *o);
            } else {
                p16(&mut loca, (*o / 2) as u16);
            }
        }

        let mut head = Vec::new();
        p32(&mut head, 0x0001_0000);
        p32(&mut head, 0x0001_0000);
        p32(&mut head, 0); // checkSumAdjustment, patched below
        p32(&mut head, 0x5F0F_3CF5);
        p16(&mut head, 0x000B);
        p16(&mut head, self.units_per_em);
        for _ in 0..4 {
            p32(&mut head, 0); // created, modified
        }
        for v in [bx0, by0, bx1, by1] {
            p16s(&mut head, v as i16);
        }
        p16(&mut head, 0); // macStyle
        p16(&mut head, 8); // lowestRecPPEM
        p16s(&mut head, 2); // fontDirectionHint
        p16s(&mut head, self.long_loca as i16);
        p16s(&mut head, 0);
        assert_eq!(head.len(), 54);

        let count = self.h_metrics.unwrap_or(n).clamp(1, n.max(1));
        let advances: Vec<u16> = self.glyphs.iter().map(|g| self.units(g.advance).clamp(0, 65535) as u16).collect();
        let mut hmtx = Vec::new();
        for (i, g) in self.glyphs.iter().enumerate() {
            let lsb = match g.shape {
                Shape::Rect { x0, .. } => self.units(x0 as i32),
                _ => 0,
            };
            if i < count {
                p16(&mut hmtx, advances[i]);
            }
            p16s(&mut hmtx, lsb as i16);
        }

        let mut hhea = Vec::new();
        p32(&mut hhea, 0x0001_0000);
        p16s(&mut hhea, self.units(self.hhea_metrics.0) as i16);
        p16s(&mut hhea, self.units(self.hhea_metrics.1) as i16);
        p16s(&mut hhea, 0);
        p16(&mut hhea, advances.iter().copied().max().unwrap_or(0));
        p16s(&mut hhea, 0);
        p16s(&mut hhea, 0);
        p16s(&mut hhea, bx1 as i16);
        p16s(&mut hhea, 1);
        p16s(&mut hhea, 0);
        p16s(&mut hhea, 0);
        for _ in 0..4 {
            p16s(&mut hhea, 0);
        }
        p16s(&mut hhea, 0);
        p16(&mut hhea, count as u16);
        assert_eq!(hhea.len(), 36);

        let mut maxp = Vec::new();
        p32(&mut maxp, 0x0001_0000);
        for v in [n as u16, 4, 1, 8, 2, 2, 0, 0, 0, 0, 0, 0, 2, 1] {
            p16(&mut maxp, v);
        }
        assert_eq!(maxp.len(), 32);

        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"maxp", maxp),
            (*b"hmtx", hmtx),
            (*b"cmap", self.cmap_table()),
            (*b"loca", loca),
            (*b"glyf", glyf),
        ];
        if let Some(fs) = self.fs_type {
            tables.push((*b"OS/2", self.os2_table(fs)));
        }
        if let Some(ps) = &self.ps_name {
            tables.push((*b"name", self.name_table(ps)));
        }
        if self.post {
            let mut post = Vec::new();
            p32(&mut post, 0x0003_0000);
            p32(&mut post, self.italic_fixed as u32);
            p16s(&mut post, -100);
            p16s(&mut post, 50);
            p32(&mut post, self.fixed_pitch);
            for _ in 0..4 {
                p32(&mut post, 0);
            }
            assert_eq!(post.len(), 32);
            tables.push((*b"post", post));
        }
        tables.retain(|(tag, _)| !self.omit.contains(tag));
        tables.extend(self.extra.iter().cloned());
        tables.sort_by_key(|(tag, _)| *tag);

        let nt = tables.len() as u16;
        let mut pow = 1u16;
        let mut sel = 0u16;
        while pow * 2 <= nt {
            pow *= 2;
            sel += 1;
        }
        let mut out = Vec::new();
        p32(&mut out, self.scaler);
        p16(&mut out, nt);
        p16(&mut out, pow * 16);
        p16(&mut out, sel);
        p16(&mut out, nt * 16 - pow * 16);
        let mut off = 12 + 16 * tables.len();
        let mut body = Vec::new();
        let mut head_offset = None;
        for (tag, data) in &tables {
            out.extend_from_slice(tag);
            p32(&mut out, checksum(data));
            p32(&mut out, off as u32);
            p32(&mut out, data.len() as u32);
            if tag == b"head" {
                head_offset = Some(off);
            }
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            off = 12 + 16 * tables.len() + body.len();
        }
        out.extend_from_slice(&body);
        if let Some(h) = head_offset {
            let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
            out[h + 8..h + 12].copy_from_slice(&adj.to_be_bytes());
        }
        out
    }
}

fn p16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn p16s(v: &mut Vec<u8>, x: i16) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn p32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn checksum(d: &[u8]) -> u32 {
    d.chunks(4).fold(0u32, |sum, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(w))
    })
}

fn u16at(d: &[u8], p: usize) -> u16 {
    u16::from_be_bytes([d[p], d[p + 1]])
}

fn u32at(d: &[u8], p: usize) -> u32 {
    u32::from_be_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
}

/// cmap subtable format 4. Runs of consecutive code points with consecutive glyph ids become delta segments,
/// other runs use `idRangeOffset` and the glyph id array.
fn cmap_format4(entries: &[(u32, u16)]) -> Vec<u8> {
    struct Seg {
        start: u16,
        end: u16,
        gids: Vec<u16>,
    }
    let mut segs: Vec<Seg> = Vec::new();
    for &(cp, gid) in entries {
        let cp = cp as u16;
        match segs.last_mut() {
            Some(s) if s.end + 1 == cp => {
                s.end = cp;
                s.gids.push(gid);
            }
            _ => segs.push(Seg { start: cp, end: cp, gids: vec![gid] }),
        }
    }
    let seg_count = segs.len() + 1; // plus the 0xFFFF terminator
    let mut ends = Vec::new();
    let mut starts = Vec::new();
    let mut deltas = Vec::new();
    let mut range_offsets = Vec::new();
    let mut glyph_array: Vec<u16> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        ends.push(s.end);
        starts.push(s.start);
        let consecutive = s.gids.windows(2).all(|w| w[1] == w[0].wrapping_add(1));
        if consecutive {
            deltas.push(s.gids[0].wrapping_sub(s.start));
            range_offsets.push(0u16);
        } else {
            deltas.push(0);
            range_offsets.push((2 * (seg_count - i) + 2 * glyph_array.len()) as u16);
            glyph_array.extend_from_slice(&s.gids);
        }
    }
    ends.push(0xFFFF);
    starts.push(0xFFFF);
    deltas.push(1);
    range_offsets.push(0);

    let mut log = 0u16;
    while (1usize << (log + 1)) <= seg_count {
        log += 1;
    }
    let search_range = 2 * (1u16 << log);
    let mut t = Vec::new();
    p16(&mut t, 4);
    p16(&mut t, (16 + 8 * seg_count + 2 * glyph_array.len()) as u16);
    p16(&mut t, 0);
    p16(&mut t, (2 * seg_count) as u16);
    p16(&mut t, search_range);
    p16(&mut t, log);
    p16(&mut t, (2 * seg_count) as u16 - search_range);
    for v in &ends {
        p16(&mut t, *v);
    }
    p16(&mut t, 0);
    for v in starts.iter().chain(&deltas).chain(&range_offsets).chain(&glyph_array) {
        p16(&mut t, *v);
    }
    t
}

/// cmap subtable format 12 with one group per run of consecutive code points and glyph ids.
fn cmap_format12(entries: &[(u32, u16)]) -> Vec<u8> {
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for &(cp, gid) in entries {
        match groups.last_mut() {
            Some(g) if g.1 + 1 == cp && g.2 + (g.1 - g.0) + 1 == gid as u32 => g.1 = cp,
            _ => groups.push((cp, cp, gid as u32)),
        }
    }
    let mut t = Vec::new();
    p16(&mut t, 12);
    p16(&mut t, 0);
    p32(&mut t, 16 + 12 * groups.len() as u32);
    p32(&mut t, 0);
    p32(&mut t, groups.len() as u32);
    for (s, e, g) in groups {
        p32(&mut t, s);
        p32(&mut t, e);
        p32(&mut t, g);
    }
    t
}

// ---------------------------------------------------------------------------------------------------------
// Reading fonts and PDFs back
// ---------------------------------------------------------------------------------------------------------

struct TableRec {
    tag: [u8; 4],
    dir: usize,
    offset: usize,
    len: usize,
}

/// Table directory of a well-formed font. Panics on malformed input; only used on fonts this file built or
/// that the library wrote.
struct Sfnt<'a> {
    data: &'a [u8],
    tables: Vec<TableRec>,
}

impl<'a> Sfnt<'a> {
    fn parse(data: &'a [u8]) -> Sfnt<'a> {
        let n = u16at(data, 4) as usize;
        let tables = (0..n)
            .map(|i| {
                let dir = 12 + 16 * i;
                let mut tag = [0u8; 4];
                tag.copy_from_slice(&data[dir..dir + 4]);
                TableRec { tag, dir, offset: u32at(data, dir + 8) as usize, len: u32at(data, dir + 12) as usize }
            })
            .collect();
        Sfnt { data, tables }
    }

    fn rec(&self, tag: &[u8; 4]) -> Option<&TableRec> {
        self.tables.iter().find(|t| &t.tag == tag)
    }

    fn get(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        self.rec(tag).map(|t| &self.data[t.offset..t.offset + t.len])
    }

    /// End of the last table's real data (padding excluded).
    fn data_end(&self) -> usize {
        self.tables.iter().map(|t| t.offset + t.len).max().unwrap_or(0)
    }
}

/// Outline bytes of every glyph, from `loca` and `glyf`.
fn glyph_slices(font: &[u8]) -> Vec<&[u8]> {
    let sf = Sfnt::parse(font);
    let head = sf.get(b"head").expect("head");
    let long = u16at(head, 50) == 1;
    let n = u16at(sf.get(b"maxp").expect("maxp"), 4) as usize;
    let loca = sf.get(b"loca").expect("loca");
    let glyf = sf.get(b"glyf").expect("glyf");
    let entry = if long { 4 } else { 2 };
    assert!(loca.len() >= (n + 1) * entry, "loca holds numGlyphs + 1 entries");
    let at = |i: usize| if long { u32at(loca, 4 * i) as usize } else { 2 * u16at(loca, 2 * i) as usize };
    (0..n)
        .map(|g| {
            let (a, b) = (at(g), at(g + 1));
            assert!(a <= b && b <= glyf.len(), "loca entry {g} is {a}..{b}, glyf has {} bytes", glyf.len());
            &glyf[a..b]
        })
        .collect()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn contains(hay: &[u8], needle: &str) -> bool {
    find(hay, needle.as_bytes()).is_some()
}

fn inflate(raw: &[u8]) -> Vec<u8> {
    miniz_oxide::inflate::decompress_to_vec_zlib(raw).expect("stream is a valid zlib stream")
}

fn load(pdf: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(pdf).expect("lopdf loads the PDF")
}

fn resolve<'a>(doc: &'a lopdf::Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => doc.get_object(*id).expect("reference resolves"),
        _ => o,
    }
}

/// Stream content with `FlateDecode` undone. Streams without a filter are returned as they are.
fn stream_bytes(s: &lopdf::Stream) -> Vec<u8> {
    match s.dict.get(b"Filter") {
        Ok(f) => {
            assert_eq!(f.as_name().expect("Filter is a name"), &b"FlateDecode"[..]);
            inflate(&s.content)
        }
        Err(_) => s.content.clone(),
    }
}

struct Embedded {
    /// Inflated `FontFile2`.
    font: Vec<u8>,
    /// Inflated `ToUnicode`.
    to_unicode: Vec<u8>,
}

/// The single embedded font program and ToUnicode CMap of `pdf`.
fn embedded(pdf: &[u8]) -> Embedded {
    let doc = load(pdf);
    let mut fonts = Vec::new();
    let mut maps = Vec::new();
    for obj in doc.objects.values() {
        let Object::Dictionary(d) = obj else { continue };
        if let Ok(r) = d.get(b"FontFile2") {
            let Object::Stream(s) = resolve(&doc, r) else { panic!("FontFile2 is not a stream") };
            assert!(s.dict.get(b"Filter").is_ok(), "FontFile2 is Flate-compressed");
            fonts.push(stream_bytes(s));
        }
        if d.get(b"Subtype").and_then(|o| o.as_name()).map_or(false, |n| n == b"Type0") {
            let r = d.get(b"ToUnicode").expect("Type0 font has a ToUnicode entry");
            let Object::Stream(s) = resolve(&doc, r) else { panic!("ToUnicode is not a stream") };
            maps.push(stream_bytes(s));
        }
    }
    assert_eq!(fonts.len(), 1, "exactly one FontFile2");
    assert_eq!(maps.len(), 1, "exactly one Type0 font");
    Embedded { font: fonts.pop().unwrap(), to_unicode: maps.pop().unwrap() }
}

/// Number of `Type0` font dictionaries.
fn type0_count(pdf: &[u8]) -> usize {
    load(pdf)
        .objects
        .values()
        .filter(|o| match o {
            Object::Dictionary(d) => d.get(b"Subtype").and_then(|o| o.as_name()).map_or(false, |n| n == b"Type0"),
            _ => false,
        })
        .count()
}

/// Inflated content stream of each page.
fn page_contents(pdf: &[u8]) -> Vec<Vec<u8>> {
    let doc = load(pdf);
    doc.get_pages()
        .values()
        .map(|&pid| {
            let page = doc.get_object(pid).unwrap().as_dict().unwrap();
            match resolve(&doc, page.get(b"Contents").expect("page has Contents")) {
                Object::Stream(s) => stream_bytes(s),
                Object::Array(a) => a
                    .iter()
                    .flat_map(|o| match resolve(&doc, o) {
                        Object::Stream(s) => stream_bytes(s),
                        other => panic!("content array holds {other:?}"),
                    })
                    .collect(),
                other => panic!("Contents is {other:?}"),
            }
        })
        .collect()
}

/// The glyph ids of every hex string that a `Tj` operator shows, in order, over all pages.
fn tj_glyphs(pdf: &[u8]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    for content in page_contents(pdf) {
        let mut i = 0;
        while i < content.len() {
            if content[i] != b'<' || content.get(i + 1) == Some(&b'<') {
                i += 1;
                continue;
            }
            let Some(rel) = content[i + 1..].iter().position(|&b| b == b'>') else { break };
            let hex: Vec<u8> =
                content[i + 1..i + 1 + rel].iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            i += rel + 2;
            let mut j = i;
            while j < content.len() && content[j].is_ascii_whitespace() {
                j += 1;
            }
            if content[j..].starts_with(b"Tj") {
                assert_eq!(hex.len() % 4, 0, "Tj string holds 2-byte glyph ids");
                out.push(
                    hex.chunks(4)
                        .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
                        .collect(),
                );
            }
        }
    }
    out
}

fn cmap_tokens(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'<' && b.get(i + 1) == Some(&b'<') {
            out.push("<<".to_string());
            i += 2;
        } else if c == b'>' && b.get(i + 1) == Some(&b'>') {
            out.push(">>".to_string());
            i += 2;
        } else if c == b'<' {
            let mut tok = String::from("<");
            i += 1;
            while i < b.len() && b[i] != b'>' {
                if !b[i].is_ascii_whitespace() {
                    tok.push(b[i] as char);
                }
                i += 1;
            }
            tok.push('>');
            i += 1;
            out.push(tok);
        } else if c == b'[' || c == b']' {
            out.push((c as char).to_string());
            i += 1;
        } else {
            let start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'<' | b'>' | b'[' | b']') {
                i += 1;
            }
            if i == start {
                i += 1;
            } else {
                out.push(String::from_utf8_lossy(&b[start..i]).into_owned());
            }
        }
    }
    out
}

fn hex_units(tok: &str) -> Vec<u16> {
    let digits = tok.trim_matches(|c| c == '<' || c == '>');
    assert_eq!(digits.len() % 4, 0, "hex string {tok} is whole UTF-16 units");
    digits.as_bytes().chunks(4).map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
}

/// Glyph id to UTF-16 units from the `bfchar` and `bfrange` sections of a ToUnicode CMap.
fn parse_to_unicode(cmap: &[u8]) -> BTreeMap<u16, Vec<u16>> {
    let text = String::from_utf8_lossy(cmap).into_owned();
    let toks = cmap_tokens(&text);
    let mut map = BTreeMap::new();
    let mut k = 0;
    while k < toks.len() {
        match toks[k].as_str() {
            "beginbfchar" => {
                k += 1;
                while k + 1 < toks.len() && toks[k] != "endbfchar" {
                    map.insert(hex_units(&toks[k])[0], hex_units(&toks[k + 1]));
                    k += 2;
                }
            }
            "beginbfrange" => {
                k += 1;
                while k + 2 < toks.len() && toks[k] != "endbfrange" {
                    let lo = hex_units(&toks[k])[0] as u32;
                    let hi = hex_units(&toks[k + 1])[0] as u32;
                    if toks[k + 2] == "[" {
                        let mut m = k + 3;
                        let mut g = lo;
                        while toks[m] != "]" {
                            map.insert(g as u16, hex_units(&toks[m]));
                            g += 1;
                            m += 1;
                        }
                        k = m + 1;
                    } else {
                        let dst = hex_units(&toks[k + 2]);
                        for g in lo..=hi {
                            let mut u = dst.clone();
                            *u.last_mut().expect("destination is not empty") += (g - lo) as u16;
                            map.insert(g as u16, u);
                        }
                        k += 3;
                    }
                }
            }
            _ => k += 1,
        }
    }
    map
}

/// Names after `/BaseFont /` in the raw PDF.
fn base_font_names(pdf: &[u8]) -> Vec<String> {
    let key = b"/BaseFont /";
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = find(&pdf[i..], key) {
        let s = i + p + key.len();
        let len = pdf[s..].iter().position(|b| b" \t\r\n/<>[]()".contains(b)).unwrap_or(pdf.len() - s);
        out.push(String::from_utf8_lossy(&pdf[s..s + len]).into_owned());
        i = s + len;
    }
    out
}

/// Subset BaseFont names (`ABCDEF+Name`).
fn subset_names(pdf: &[u8]) -> Vec<String> {
    base_font_names(pdf).into_iter().filter(|n| n.contains('+')).collect()
}

/// The six-letter subset tag; checks the `ABCDEF+` form on the way.
fn subset_tag(pdf: &[u8]) -> String {
    let names = subset_names(pdf);
    assert!(!names.is_empty(), "no subset BaseFont in the PDF: {:?}", base_font_names(pdf));
    for n in &names {
        let (tag, rest) = n.split_once('+').unwrap();
        assert!(tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()), "bad subset tag in {n}");
        assert!(!rest.is_empty(), "no font name after the tag in {n}");
        assert_eq!(*n, names[0], "every subset BaseFont is the same");
    }
    names[0].split_once('+').unwrap().0.to_string()
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `qpdf --check` must accept `pdf`. The scratch file lives in the temp dir and is removed afterwards.
fn assert_qpdf_ok(pdf: &[u8], name: &str) {
    let path = std::env::temp_dir().join(format!("pdfgen-fonts-{}-{name}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let _guard = TempFile(path.clone());
    let out = Command::new("qpdf")
        .arg("--check")
        .arg(&path)
        .output()
        .expect("qpdf must be installed to run these tests (apt install qpdf)");
    assert!(
        out.status.success(),
        "qpdf --check rejected {name}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

// ---------------------------------------------------------------------------------------------------------
// Document helpers
// ---------------------------------------------------------------------------------------------------------

fn doc_with(spec: &FontSpec, text: &str, size: f32) -> Document {
    let mut d = Document::new();
    let id = d.add_font(spec.build()).expect("synthetic font is accepted");
    d.add_text(text, id, size);
    d
}

fn render(spec: &FontSpec, text: &str) -> Vec<u8> {
    doc_with(spec, text, 12.0).render().expect("document renders")
}

/// Every combination of cmap format, loca format and unitsPerEm.
fn variants() -> Vec<(String, FontSpec)> {
    let mut v = Vec::new();
    for fmt in [CmapFormat::Format4, CmapFormat::Format12] {
        for long_loca in [false, true] {
            for upm in [1000u16, 2048] {
                let spec = FontSpec { cmap_format: fmt, long_loca, units_per_em: upm, ..FontSpec::new() };
                v.push((format!("{fmt:?}-long{long_loca}-upm{upm}"), spec));
            }
        }
    }
    v
}

fn assert_bad_font(r: Result<FontId, Error>, what: &str) {
    match r {
        Err(Error::BadFont(_)) => {}
        other => panic!("{what}: expected Err(BadFont), got {other:?}"),
    }
}

fn set_u32(d: &mut [u8], pos: usize, v: u32) {
    d[pos..pos + 4].copy_from_slice(&v.to_be_bytes());
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

// ---------------------------------------------------------------------------------------------------------
// Rendering and PDF structure
// ---------------------------------------------------------------------------------------------------------

#[test]
fn custom_font_renders_a_valid_cid_font_pdf() {
    let spec = FontSpec::new();
    let pdf = render(&spec, MAPPED_TEXT);
    assert!(pdf.starts_with(b"%PDF-2.0"));
    for needle in ["/Type0", "/Identity-H", "/CIDFontType2", "/FontFile2", "/ToUnicode"] {
        assert!(contains(&pdf, needle), "PDF lacks {needle}");
    }
    let names = subset_names(&pdf);
    assert!(!names.is_empty());
    for n in &names {
        let (tag, name) = n.split_once('+').unwrap();
        assert!(tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()), "bad tag in {n}");
        assert_eq!(name, PS_NAME);
    }
    subset_tag(&pdf);

    // Structure through lopdf: descendant font maps CIDs to glyph ids unchanged and has widths.
    let doc = load(&pdf);
    let mut descendants = 0;
    for obj in doc.objects.values() {
        let Object::Dictionary(d) = obj else { continue };
        if d.get(b"Subtype").and_then(|o| o.as_name()).map_or(false, |n| n == b"CIDFontType2") {
            descendants += 1;
            assert_eq!(d.get(b"CIDToGIDMap").unwrap().as_name().unwrap(), b"Identity");
            assert!(d.get(b"W").is_ok(), "descendant font has a W array");
            assert!(d.get(b"FontDescriptor").is_ok());
        }
        if d.get(b"Subtype").and_then(|o| o.as_name()).map_or(false, |n| n == b"Type0") {
            assert_eq!(d.get(b"Encoding").unwrap().as_name().unwrap(), b"Identity-H");
        }
    }
    assert_eq!(descendants, 1);
    assert_qpdf_ok(&pdf, "structure");
}

#[test]
fn custom_font_pdf_passes_qpdf_for_every_font_variant() {
    for (label, spec) in variants() {
        let pdf = render(&spec, MAPPED_TEXT);
        assert!(contains(&pdf, "/FontFile2"), "{label}");
        assert_qpdf_ok(&pdf, &label);
    }
}

#[test]
fn font_without_optional_tables_renders_with_a_subset_name() {
    let pdf = render(&FontSpec::minimal(), "ABC");
    subset_tag(&pdf);
    assert_qpdf_ok(&pdf, "minimal");
}

#[test]
fn postscript_name_is_sanitised_for_the_pdf_name() {
    let names = ["We!rd N\u{e4}me (1)/<>%# \u{4E2D}".to_string(), "LongName".repeat(40)];
    for name in names {
        let spec = FontSpec { ps_name: Some(name), ..FontSpec::new() };
        let pdf = render(&spec, "AB");
        subset_tag(&pdf);
        for n in subset_names(&pdf) {
            let rest = n.split_once('+').unwrap().1;
            assert!(!rest.is_empty() && rest.len() <= 40, "name part {rest:?} is 1..=40 chars");
            assert!(rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'), "{rest:?}");
        }
        assert_qpdf_ok(&pdf, "sanitised-name");
    }
}

#[test]
fn empty_and_whitespace_text_in_a_custom_font_renders() {
    for (i, text) in ["", " ", "\n\n", "  A  "].iter().enumerate() {
        let pdf = render(&FontSpec::new(), text);
        load(&pdf);
        assert_qpdf_ok(&pdf, &format!("blank-text-{i}"));
    }
    let pdf = render(&FontSpec::new(), "A\nB");
    assert_eq!(tj_glyphs(&pdf), vec![vec![G_A], vec![G_B]]);
}

#[test]
fn text_is_written_as_two_byte_glyph_ids() {
    for (label, spec) in variants() {
        let pdf = render(&spec, MAPPED_TEXT);
        let want: Vec<u16> = MAPPED_TEXT.chars().map(|c| spec.gid_of(c)).collect();
        assert_eq!(tj_glyphs(&pdf), vec![want], "{label}");
    }
}

#[test]
fn font_ref_variants_are_accepted_by_add_text() {
    let mut a = Document::new();
    let id = a.add_font(FontSpec::new().build()).unwrap();
    a.add_text("AB", FontRef::Custom(id), 12.0).add_text("AB", FontRef::Standard(Font::Courier), 12.0);
    let mut b = Document::new();
    let id_b = b.add_font(FontSpec::new().build()).unwrap();
    b.add_text("AB", id_b, 12.0).add_text("AB", Font::Courier, 12.0);
    assert_eq!(a.render().unwrap(), b.render().unwrap());
    assert!(type0_count(&a.render().unwrap()) == 1);
}

// ---------------------------------------------------------------------------------------------------------
// Embedded streams
// ---------------------------------------------------------------------------------------------------------

#[test]
fn to_unicode_maps_each_used_glyph_to_its_code_point() {
    for (label, spec) in variants() {
        let text = format!("{MAPPED_TEXT}A"); // repeated character
        let pdf = render(&spec, &text);
        let map = parse_to_unicode(&embedded(&pdf).to_unicode);
        let used: BTreeSet<u16> = text.chars().map(|c| spec.gid_of(c)).collect();
        for c in text.chars() {
            let gid = spec.gid_of(c);
            if gid == 0 {
                continue; // unmapped here (astral character in a format 4 font)
            }
            let want: Vec<u16> = c.encode_utf16(&mut [0; 2]).to_vec();
            assert_eq!(map.get(&gid), Some(&want), "{label}: glyph {gid} should map to {c:?}");
        }
        for gid in map.keys() {
            assert!(*gid == 0 || used.contains(gid), "{label}: ToUnicode maps unused glyph {gid}");
        }
    }
}

#[test]
fn to_unicode_writes_an_astral_character_as_a_surrogate_pair() {
    let pdf = render(&FontSpec::new(), "\u{1F600}");
    let map = parse_to_unicode(&embedded(&pdf).to_unicode);
    assert_eq!(map.get(&G_ASTRAL), Some(&vec![0xD83D, 0xDE00]));
}

/// Checks that the subset font of `pdf` has outlines for `text`'s glyphs, `.notdef` and composite components,
/// and for nothing else, and that those outlines are the original ones.
fn assert_subset_outlines(label: &str, spec: &FontSpec, pdf: &[u8], text: &str) {
    let sub_font = embedded(pdf).font;
    let orig = spec.build();
    let orig_g = glyph_slices(&orig);
    let sub_g = glyph_slices(&sub_font);
    assert_eq!(sub_g.len(), orig_g.len(), "{label}: subset keeps the original glyph ids");

    let mut want: BTreeSet<u16> = BTreeSet::from([G_NOTDEF]);
    want.extend(text.chars().map(|c| spec.gid_of(c)));
    loop {
        let before = want.len();
        for g in want.clone() {
            if let Shape::Composite(parts) = &spec.glyphs[g as usize].shape {
                want.extend(parts.iter().copied());
            }
        }
        if want.len() == before {
            break;
        }
    }
    let want: BTreeSet<u16> = want.into_iter().filter(|&g| !orig_g[g as usize].is_empty()).collect();
    let got: BTreeSet<u16> = (0..sub_g.len() as u16).filter(|&g| !sub_g[g as usize].is_empty()).collect();
    assert_eq!(got, want, "{label}: glyphs with an outline in the subset");
    for g in &want {
        assert!(
            sub_g[*g as usize].starts_with(orig_g[*g as usize]),
            "{label}: outline of glyph {g} differs from the original"
        );
    }
}

#[test]
fn subset_font_holds_outlines_only_for_used_glyphs_notdef_and_components() {
    for (label, spec) in variants() {
        let pdf = render(&spec, MAPPED_TEXT);
        assert_subset_outlines(&label, &spec, &pdf, MAPPED_TEXT);
    }
}

#[test]
fn subset_of_a_composite_glyph_keeps_exactly_its_components() {
    let spec = FontSpec::new();
    let pdf = render(&spec, &COMPOSITE.to_string());
    assert_subset_outlines("composite only", &spec, &pdf, &COMPOSITE.to_string());
    let sub = embedded(&pdf).font;
    let g = glyph_slices(&sub);
    for gid in [G_NOTDEF, G_A, G_B, G_COMPOSITE] {
        assert!(!g[gid as usize].is_empty(), "glyph {gid} must have an outline");
    }
    for gid in [G_C, G_NARROW, G_WIDE, G_CYRILLIC, G_CJK, G_ASTRAL, G_D, G_E] {
        assert!(g[gid as usize].is_empty(), "glyph {gid} must have no outline");
    }
}

#[test]
fn subset_of_only_missing_characters_keeps_notdef() {
    let spec = FontSpec::new();
    let pdf = render(&spec, "QQ");
    assert_subset_outlines("only notdef", &spec, &pdf, "QQ");
}

#[test]
fn subset_font_has_the_tables_a_viewer_needs() {
    let pdf = render(&FontSpec::new(), MAPPED_TEXT);
    let font = embedded(&pdf).font;
    assert!(matches!(u32at(&font, 0), 0x0001_0000 | 0x7472_7565), "TrueType scaler type");
    let sf = Sfnt::parse(&font);
    for tag in [b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp"] {
        assert!(sf.rec(tag).is_some(), "subset lacks {}", String::from_utf8_lossy(tag));
    }
    assert_eq!(u16at(sf.get(b"maxp").unwrap(), 4), FontSpec::new().glyphs.len() as u16);
}

// ---------------------------------------------------------------------------------------------------------
// Unused fonts, determinism, missing glyphs
// ---------------------------------------------------------------------------------------------------------

#[test]
fn unused_font_is_not_written_and_output_matches_the_document_without_it() {
    let mut with = Document::new();
    with.add_font(FontSpec::new().build()).unwrap();
    with.add_text("Plain text", Font::Helvetica, 12.0);
    let mut without = Document::new();
    without.add_text("Plain text", Font::Helvetica, 12.0);
    let a = with.render().unwrap();
    assert!(!contains(&a, "/Type0"));
    assert!(!contains(&a, "/FontFile2"));
    assert_eq!(a, without.render().unwrap());
}

#[test]
fn only_the_fonts_used_by_text_are_embedded() {
    let second = FontSpec { ps_name: Some("Second-Font".into()), ..FontSpec::new() };
    let mut d = Document::new();
    let _first = d.add_font(FontSpec::new().build()).unwrap();
    let id2 = d.add_font(second.build()).unwrap();
    d.add_text("AB", id2, 12.0);
    let pdf = d.render().unwrap();
    assert_eq!(type0_count(&pdf), 1);
    assert!(contains(&pdf, "+Second-Font"));
    assert!(!contains(&pdf, PS_NAME));
    assert_qpdf_ok(&pdf, "two-fonts-one-used");
}

#[test]
fn two_used_fonts_are_both_embedded() {
    let second = FontSpec { ps_name: Some("Second-Font".into()), long_loca: true, ..FontSpec::new() };
    let mut d = Document::new();
    let id1 = d.add_font(FontSpec::new().build()).unwrap();
    let id2 = d.add_font(second.build()).unwrap();
    d.add_text("AB", id1, 12.0).add_text("CD", id2, 12.0).add_text("plain", Font::Courier, 12.0);
    let pdf = d.render().unwrap();
    assert_eq!(type0_count(&pdf), 2);
    assert!(contains(&pdf, &format!("+{PS_NAME}")));
    assert!(contains(&pdf, "+Second-Font"));
    assert_qpdf_ok(&pdf, "two-fonts-used");
}

#[test]
fn same_input_gives_identical_bytes() {
    let a = render(&FontSpec::new(), MAPPED_TEXT);
    let b = render(&FontSpec::new(), MAPPED_TEXT);
    assert_eq!(a, b);
}

#[test]
fn different_text_gives_a_different_subset_tag() {
    let a = subset_tag(&render(&FontSpec::new(), "A"));
    let b = subset_tag(&render(&FontSpec::new(), "B"));
    let c = subset_tag(&render(&FontSpec::new(), "AB"));
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(b, c);
    // The same glyphs in another order or count keep the tag: it depends on the glyph set.
    assert_eq!(c, subset_tag(&render(&FontSpec::new(), "BAAB")));
}

#[test]
fn missing_glyph_is_written_as_glyph_zero() {
    let spec = FontSpec::new();
    let pdf = render(&spec, "AQB");
    assert_eq!(tj_glyphs(&pdf), vec![vec![G_A, G_NOTDEF, G_B]]);
    // An astral character without a glyph is one glyph 0, not two.
    let pdf = render(&spec, "A\u{1F601}B");
    assert_eq!(tj_glyphs(&pdf), vec![vec![G_A, G_NOTDEF, G_B]]);
    // A format 4 font cannot map above U+FFFF at all.
    let f4 = FontSpec { cmap_format: CmapFormat::Format4, ..FontSpec::new() };
    let pdf = render(&f4, "A\u{1F600}B");
    assert_eq!(tj_glyphs(&pdf), vec![vec![G_A, G_NOTDEF, G_B]]);
    assert_qpdf_ok(&pdf, "missing-glyph");
}

// ---------------------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------------------

fn line_lengths(spec: &FontSpec, ch: char, count: usize) -> Vec<usize> {
    let d = doc_with(spec, &ch.to_string().repeat(count), 10.0);
    tj_glyphs(&d.render().unwrap()).iter().map(Vec::len).collect()
}

#[test]
fn layout_uses_the_advances_of_the_font() {
    for upm in [1000u16, 2048] {
        let spec = FontSpec { units_per_em: upm, ..FontSpec::new() };
        // Text area is 495 pt wide. At 10 pt a narrow glyph (100/1000 em) is 1 pt, a wide one (1000/1000 em) 10 pt.
        let narrow = line_lengths(&spec, 'i', 200);
        let wide = line_lengths(&spec, 'W', 200);
        assert_eq!(narrow, vec![200], "upm {upm}: 200 narrow glyphs fit one line");
        assert_eq!(wide, vec![49, 49, 49, 49, 4], "upm {upm}: 49 wide glyphs fit a line");
        let pdf = doc_with(&spec, &"W".repeat(200), 10.0).render().unwrap();
        let glyphs: Vec<u16> = tj_glyphs(&pdf).concat();
        assert_eq!(glyphs, vec![G_WIDE; 200], "no glyph lost or invented when wrapping");
    }
}

#[test]
fn glyphs_beyond_number_of_h_metrics_reuse_the_last_advance() {
    // Glyphs 0..=5 have full metrics; glyph 6 (Cyrillic, own advance 800) takes glyph 5's advance of 1000.
    let spec = FontSpec { h_metrics: Some(6), ..FontSpec::new() };
    assert_eq!(line_lengths(&spec, CYRILLIC, 200), vec![49, 49, 49, 49, 4]);
    let full = FontSpec::new();
    assert_eq!(line_lengths(&full, CYRILLIC, 200), vec![61, 61, 61, 17]);
}

#[test]
fn wrapping_breaks_at_spaces_using_the_space_glyph_advance() {
    // 'W' 10 pt + space 3 pt at 10 pt: "W W W ..." packs 38 words in 495 pt (38 * 10 + 37 * 3 = 491).
    let text = vec!["W"; 80].join(" ");
    let d = doc_with(&FontSpec::new(), &text, 10.0);
    let lines = tj_glyphs(&d.render().unwrap());
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].len(), 38 * 2 - 1);
    assert!(lines[0].iter().enumerate().all(|(i, g)| *g == if i % 2 == 0 { G_WIDE } else { G_SPACE }));
}

// ---------------------------------------------------------------------------------------------------------
// Rejections
// ---------------------------------------------------------------------------------------------------------

#[test]
fn empty_short_and_garbage_input_is_rejected() {
    assert_bad_font(Document::new().add_font(Vec::new()), "empty");
    assert_bad_font(Document::new().add_font(vec![0, 1, 0]), "3 bytes");
    assert_bad_font(Document::new().add_font(vec![0; 12]), "12 zero bytes");
    assert_bad_font(Document::new().add_font(vec![0; 4096]), "4 KiB of zeros");
    assert_bad_font(Document::new().add_font(b"%PDF-2.0\n1 0 obj\n<<>>\nendobj\n".to_vec()), "PDF text");

    let mut rng = Lcg(0x1234_5678_9ABC_DEF0);
    let garbage: Vec<u8> = (0..3000).map(|_| rng.next() as u8).collect();
    assert_bad_font(Document::new().add_font(garbage.clone()), "random bytes");
    let mut with_scaler = garbage.clone();
    with_scaler[..4].copy_from_slice(&[0, 1, 0, 0]);
    assert_bad_font(Document::new().add_font(with_scaler), "random bytes behind a TrueType scaler");

    // A table directory that claims far more tables than the file holds.
    let mut many = vec![0u8; 200];
    many[..4].copy_from_slice(&[0, 1, 0, 0]);
    many[4..6].copy_from_slice(&0xFFFFu16.to_be_bytes());
    assert_bad_font(Document::new().add_font(many), "65535 tables in 200 bytes");
    let mut none = vec![0u8; 200];
    none[..4].copy_from_slice(&[0, 1, 0, 0]);
    assert_bad_font(Document::new().add_font(none), "no tables");
}

#[test]
fn every_truncation_of_a_valid_font_is_rejected_or_harmless() {
    for spec in [FontSpec::new(), FontSpec { cmap_format: CmapFormat::Format4, long_loca: true, ..FontSpec::new() }] {
        let font = spec.build();
        let end = Sfnt::parse(&font).data_end();
        assert!(end <= font.len());
        for len in 0..font.len() {
            let r = Document::new().add_font(font[..len].to_vec());
            if len < end {
                assert_bad_font(r, &format!("font cut to {len} of {} bytes (table data ends at {end})", font.len()));
            } else {
                // Only table padding is missing: either answer is fine, a panic is not.
                let _ = r;
            }
        }
        assert!(Document::new().add_font(font.clone()).is_ok(), "the untruncated font is accepted");
    }
}

#[test]
fn otto_scaler_and_cff_fonts_are_rejected() {
    let font = FontSpec { scaler: u32::from_be_bytes(*b"OTTO"), ..FontSpec::new() }.build();
    assert_bad_font(Document::new().add_font(font), "OTTO scaler with glyf tables");
    let cff = FontSpec {
        scaler: u32::from_be_bytes(*b"OTTO"),
        omit: vec![*b"glyf", *b"loca"],
        extra: vec![(*b"CFF ", vec![1, 0, 4, 1, 0, 0, 0, 0])],
        ..FontSpec::new()
    }
    .build();
    assert_bad_font(Document::new().add_font(cff), "CFF font");
}

#[test]
fn collections_and_woff_are_rejected() {
    let font = FontSpec::new().build();
    let mut ttc = b"ttcf".to_vec();
    ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    ttc.extend_from_slice(&1u32.to_be_bytes());
    ttc.extend_from_slice(&16u32.to_be_bytes());
    ttc.extend_from_slice(&font);
    assert_bad_font(Document::new().add_font(ttc), "ttcf collection");
    let mut tag_only = font.clone();
    tag_only[..4].copy_from_slice(b"ttcf");
    assert_bad_font(Document::new().add_font(tag_only), "ttcf tag on a single font");
    let mut woff = font.clone();
    woff[..4].copy_from_slice(b"wOFF");
    assert_bad_font(Document::new().add_font(woff), "WOFF");
    let mut woff2 = font;
    woff2[..4].copy_from_slice(b"wOF2");
    assert_bad_font(Document::new().add_font(woff2), "WOFF2");
}

#[test]
fn variable_fonts_are_rejected() {
    let font = FontSpec { extra: vec![(*b"fvar", vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])], ..FontSpec::new() };
    assert_bad_font(Document::new().add_font(font.build()), "fvar table");
}

#[test]
fn missing_required_tables_are_rejected() {
    for tag in [b"cmap", b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp"] {
        let font = FontSpec { omit: vec![*tag], ..FontSpec::new() }.build();
        assert_bad_font(Document::new().add_font(font), &format!("missing {}", String::from_utf8_lossy(tag)));
    }
}

#[test]
fn table_offsets_and_lengths_outside_the_file_are_rejected() {
    let font = FontSpec::new().build();
    let sf = Sfnt::parse(&font);
    for tag in [b"cmap", b"glyf", b"head", b"hmtx", b"loca", b"maxp"] {
        let dir = sf.rec(tag).unwrap().dir;
        let len = font.len() as u32;
        for (what, offset, length) in [
            ("offset at end of file", len, 4u32),
            ("offset past end of file", len + 1000, 4),
            ("offset near u32::MAX", 0xFFFF_FFF0, 4),
            ("offset + length overflows u32", 0xFFFF_FFFF, 16),
            ("length far past the end", 12, 0xFFFF_FFFF),
            ("length one past the end", 12, len),
        ] {
            let mut f = font.clone();
            set_u32(&mut f, dir + 8, offset);
            set_u32(&mut f, dir + 12, length);
            assert_bad_font(Document::new().add_font(f), &format!("{} {what}", String::from_utf8_lossy(tag)));
        }
    }
}

#[test]
fn restricted_no_subsetting_or_bitmap_only_license_is_rejected_but_other_embedding_bits_are_accepted() {
    // 0x0002 restricted licence, even with another usage bit set (the OpenType spec lets the least restrictive
    // bit win; pdfgen takes the conservative reading and rejects). 0x0100 no subsetting: pdfgen always
    // subsets. 0x0200 bitmap only: pdfgen embeds outlines.
    for fs in [0x0002u16, 0x0006, 0x0102, 0xFFFF, 0x0100, 0x0300, 0x0200, 0x0204] {
        let font = FontSpec { fs_type: Some(fs), ..FontSpec::new() }.build();
        assert_bad_font(Document::new().add_font(font), &format!("fsType {fs:#06x}"));
    }
    for fs in [0x0000u16, 0x0004, 0x0008, 0x000C] {
        let spec = FontSpec { fs_type: Some(fs), ..FontSpec::new() };
        let mut d = Document::new();
        let id = d.add_font(spec.build()).unwrap_or_else(|e| panic!("fsType {fs:#06x} must be accepted: {e:?}"));
        d.add_text("AB", id, 12.0);
        d.render().unwrap_or_else(|e| panic!("fsType {fs:#06x} must render: {e:?}"));
    }
}

#[test]
fn an_os2_table_too_short_for_fs_type_is_rejected() {
    let spec = FontSpec { omit: vec![*b"OS/2"], extra: vec![(*b"OS/2", vec![0; 4])], ..FontSpec::new() };
    assert_bad_font(Document::new().add_font(spec.build()), "4-byte OS/2");
}

#[test]
fn a_duplicate_table_directory_entry_is_rejected() {
    // A second entry could hide a restricted OS/2 behind a clean one, or alias another table's bytes.
    let spec = FontSpec { extra: vec![(*b"hhea", vec![0; 36])], ..FontSpec::new() };
    assert_bad_font(Document::new().add_font(spec.build()), "second hhea entry");
    let spec = FontSpec { extra: vec![(*b"fpgm", vec![1, 2]), (*b"fpgm", vec![3, 4])], ..FontSpec::new() };
    assert_bad_font(Document::new().add_font(spec.build()), "second fpgm entry");
}

#[test]
fn a_name_table_of_repeated_long_records_is_cheap_to_read() {
    // 65535 records, each claiming the same 64 KiB with no usable character: 4 billion byte steps if every
    // record were scanned in full.
    let count = 65535usize;
    let mut name = vec![0u8, 0, 0xFF, 0xFF, 0, 0];
    for _ in 0..count {
        name.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 6, 0xFF, 0xFF, 0, 0]);
    }
    let spec = FontSpec { omit: vec![*b"name"], extra: vec![(*b"name", name)], ..FontSpec::new() };
    let font = spec.build();
    let start = std::time::Instant::now();
    let mut d = Document::new();
    let id = d.add_font(font).expect("the font is valid; its name is just unusable");
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "add_font took {:?}", start.elapsed());
    d.add_text("AB", id, 12.0);
    let pdf = d.render().unwrap();
    let names = subset_names(&pdf);
    assert!(!names.is_empty() && names.iter().all(|n| n.ends_with("+Embedded")), "{names:?}");
}

#[test]
fn font_over_16_mib_is_rejected() {
    let mut big = FontSpec::new().build();
    big.resize((16 << 20) + 1, 0);
    assert_bad_font(Document::new().add_font(big), "16 MiB + 1 byte");
}

#[test]
fn the_65th_font_in_a_document_is_rejected() {
    let font = FontSpec::new().build();
    let mut d = Document::new();
    let mut ids = Vec::new();
    for i in 0..64 {
        ids.push(d.add_font(font.clone()).unwrap_or_else(|e| panic!("font {} must be accepted: {e:?}", i + 1)));
    }
    assert_bad_font(d.add_font(font.clone()), "65th font");
    assert_bad_font(d.add_font(font), "66th font");
    // The document is still usable with the fonts it holds.
    d.add_text("AB", ids[63], 12.0);
    let pdf = d.render().unwrap();
    assert_eq!(type0_count(&pdf), 1);
}

// ---------------------------------------------------------------------------------------------------------
// Mutation robustness
// ---------------------------------------------------------------------------------------------------------

fn pick_position(rng: &mut Lcg, len: usize, regions: &[(usize, usize)]) -> usize {
    if len == 0 {
        return 0;
    }
    if rng.below(2) == 0 {
        let (offset, rlen) = regions[rng.below(regions.len())];
        if rlen > 0 {
            return (offset + rng.below(rlen)).min(len - 1);
        }
    }
    rng.below(len)
}

fn mutate(font: &mut Vec<u8>, rng: &mut Lcg, regions: &[(usize, usize)]) {
    const U16S: [u16; 7] = [0, 1, 2, 0x7FFF, 0x8000, 0xFFFE, 0xFFFF];
    const U32S: [u32; 7] = [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x00FF_FFFF, 0x0100_0000];
    let pos = pick_position(rng, font.len(), regions);
    match rng.below(6) {
        0 => {
            if let Some(b) = font.get_mut(pos) {
                *b = rng.next() as u8;
            }
        }
        1 => {
            if let Some(b) = font.get_mut(pos) {
                *b = [0x00, 0xFF, 0x80, 0x7F][rng.below(4)];
            }
        }
        2 => {
            if pos + 2 <= font.len() {
                font[pos..pos + 2].copy_from_slice(&U16S[rng.below(U16S.len())].to_be_bytes());
            }
        }
        3 => {
            if pos + 4 <= font.len() {
                font[pos..pos + 4].copy_from_slice(&U32S[rng.below(U32S.len())].to_be_bytes());
            }
        }
        4 => {
            if let Some(b) = font.get_mut(pos) {
                *b ^= 1 << rng.below(8);
            }
        }
        _ => font.truncate(pos),
    }
}

fn run_with_timeout<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(secs)).unwrap_or_else(|e| panic!("did not finish within {secs}s: {e:?}"))
}

#[test]
fn mutated_fonts_never_panic_or_hang() {
    const ITERATIONS: usize = 6000;
    let result = run_with_timeout(120, || {
        let bases: Vec<FontSpec> = vec![
            FontSpec { cmap_format: CmapFormat::Format4, ..FontSpec::new() },
            FontSpec { long_loca: true, units_per_em: 2048, ..FontSpec::new() },
            FontSpec { h_metrics: Some(6), ..FontSpec::new() },
            FontSpec { cmap_format: CmapFormat::Format4, long_loca: true, ..FontSpec::minimal() },
            FontSpec { fs_type: Some(0x0004), post: false, ..FontSpec::new() },
        ];
        let fonts: Vec<Vec<u8>> = bases.iter().map(FontSpec::build).collect();
        let regions: Vec<Vec<(usize, usize)>> = fonts
            .iter()
            .map(|f| {
                let sf = Sfnt::parse(f);
                let mut r = vec![(0, 12 + 16 * sf.tables.len())];
                r.extend(sf.tables.iter().map(|t| (t.offset, t.len)));
                r
            })
            .collect();
        let mut rng = Lcg(0x5EED_F0B7_0000_0001);
        let (mut accepted, mut rendered) = (0usize, 0usize);
        for i in 0..ITERATIONS {
            let which = i % fonts.len();
            let mut font = fonts[which].clone();
            let count = if i % 3 == 0 { 1 } else { 1 + rng.below(6) };
            for _ in 0..count {
                mutate(&mut font, &mut rng, &regions[which]);
            }
            let copy = font.clone();
            let outcome = std::panic::catch_unwind(move || {
                let mut d = Document::new();
                let Ok(id) = d.add_font(font) else { return (false, false) };
                d.add_text("A\u{416}\u{4E2D}\u{1F600}\u{C4} iW BCDE Q", id, 12.0);
                (true, d.render().is_ok())
            });
            match outcome {
                Ok((a, r)) => {
                    accepted += a as usize;
                    rendered += r as usize;
                }
                Err(_) => {
                    let hex: String = copy.iter().map(|b| format!("{b:02x}")).collect();
                    return Err(format!("panic at iteration {i} (base font {which}); font bytes: {hex}"));
                }
            }
        }
        Ok((accepted, rendered))
    });
    let (accepted, rendered) = result.unwrap_or_else(|e| panic!("{e}"));
    // Many mutations hit padding or unused bytes: the test must really exercise the render path.
    assert!(accepted > 100, "only {accepted} mutated fonts were accepted");
    assert!(rendered > 100, "only {rendered} mutated fonts rendered");
}

#[test]
fn every_single_byte_value_change_of_the_directory_and_head_never_panics() {
    let font = FontSpec { cmap_format: CmapFormat::Format4, ..FontSpec::new() }.build();
    let sf = Sfnt::parse(&font);
    let head = sf.rec(b"head").unwrap();
    let mut positions: Vec<usize> = (0..12 + 16 * sf.tables.len()).collect();
    positions.extend(head.offset..head.offset + head.len);
    for pos in positions {
        for v in [0x00u8, 0x01, 0x7F, 0x80, 0xFF] {
            let mut f = font.clone();
            f[pos] = v;
            let mut d = Document::new();
            if let Ok(id) = d.add_font(f) {
                d.add_text("A\u{416}\u{4E2D}\u{C4}", id, 12.0);
                let _ = d.render();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Font ids
// ---------------------------------------------------------------------------------------------------------

#[test]
fn font_id_from_another_document_is_rejected_at_render() {
    let mut a = Document::new();
    let id = a.add_font(FontSpec::new().build()).unwrap();
    a.add_text("AB", id, 12.0);
    assert!(a.render().is_ok());

    // A document that holds no font.
    let mut empty = Document::new();
    empty.add_text("AB", id, 12.0);
    assert!(matches!(empty.render(), Err(Error::BadFont(_))), "id used in a document without fonts");

    // A document that holds a font at the same index.
    let mut other = Document::new();
    let _own = other.add_font(FontSpec::new().build()).unwrap();
    other.add_text("AB", id, 12.0);
    assert!(matches!(other.render(), Err(Error::BadFont(_))), "id used in a document with its own font");

    // An id past the end of a document that did create it.
    let mut b = Document::new();
    let _b0 = b.add_font(FontSpec::new().build()).unwrap();
    let b1 = b.add_font(FontSpec::new().build()).unwrap();
    let mut c = Document::new();
    let _c0 = c.add_font(FontSpec::new().build()).unwrap();
    c.add_text("AB", b1, 12.0);
    assert!(matches!(c.render(), Err(Error::BadFont(_))), "id out of range");
}

#[test]
fn clone_of_a_document_accepts_its_font_ids() {
    let mut a = Document::new();
    let id = a.add_font(FontSpec::new().build()).unwrap();
    a.add_text("AB", id, 12.0);
    let mut b = a.clone();
    assert_eq!(a.render().unwrap(), b.render().unwrap());
    b.add_text("CD", id, 12.0);
    let pdf = b.render().unwrap();
    assert_eq!(type0_count(&pdf), 1);
    assert_eq!(tj_glyphs(&pdf), vec![vec![G_A, G_B], vec![G_C, G_D]]);

    // A font added to the clone is usable there; the original does not hold it.
    let id2 = b.add_font(FontSpec { ps_name: Some("Second-Font".into()), ..FontSpec::new() }.build()).unwrap();
    b.add_text("E", id2, 12.0);
    assert!(b.render().is_ok());
    a.add_text("E", id2, 12.0);
    assert!(matches!(a.render(), Err(Error::BadFont(_))));
}

#[test]
fn font_ids_of_diverged_clones_are_not_interchangeable() {
    let mut a = Document::new();
    let shared = a.add_font(FontSpec::new().build()).unwrap();
    let mut b = a.clone();
    // Both clones now add a second font at the same position.
    let a2 = a.add_font(FontSpec { ps_name: Some("A-Second".into()), ..FontSpec::new() }.build()).unwrap();
    let b2 = b.add_font(FontSpec { ps_name: Some("B-Second".into()), ..FontSpec::new() }.build()).unwrap();

    a.add_text("AB", shared, 12.0);
    b.add_text("AB", shared, 12.0);
    assert!(a.render().is_ok() && b.render().is_ok(), "the font both clones hold works in both");

    let mut a_bad = a.clone();
    a_bad.add_text("E", b2, 12.0);
    assert!(matches!(a_bad.render(), Err(Error::BadFont(_))), "b's second font must not render in a");
    let mut b_bad = b.clone();
    b_bad.add_text("E", a2, 12.0);
    assert!(matches!(b_bad.render(), Err(Error::BadFont(_))), "a's second font must not render in b");

    a.add_text("E", a2, 12.0);
    assert!(a.render().is_ok(), "a font works in the document that added it");
}

#[test]
fn hinting_tables_are_kept_in_the_subset() {
    let hint: Vec<([u8; 4], Vec<u8>)> =
        vec![(*b"cvt ", vec![0, 1, 0, 2]), (*b"fpgm", vec![0xB0, 0x00, 0x2D]), (*b"prep", vec![0xB8, 0x01, 0x00, 0x2D])];
    let spec = FontSpec { extra: hint.clone(), ..FontSpec::new() };
    let font = embedded(&render(&spec, "AB")).font;
    let sfnt = Sfnt::parse(&font);
    for (tag, bytes) in &hint {
        assert_eq!(sfnt.get(tag), Some(&bytes[..]), "table {} is copied unchanged", String::from_utf8_lossy(tag));
    }

    let plain = embedded(&render(&FontSpec::new(), "AB")).font;
    let sfnt = Sfnt::parse(&plain);
    for tag in [b"cvt ", b"fpgm", b"prep"] {
        assert!(sfnt.get(tag).is_none(), "a font without {} gets none", String::from_utf8_lossy(tag));
    }
}

// ---------------------------------------------------------------------------------------------------------
// Numbers written to the PDF versus the font
// ---------------------------------------------------------------------------------------------------------

/// `round(v * 1000 / units_per_em)`, halves rounded up. The division is exact in f64 for the divisors used here.
fn per_thousand(v: i64, units_per_em: u16) -> i64 {
    (v as f64 * 1000.0 / f64::from(units_per_em) + 0.5).floor() as i64
}

fn number(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => f64::from(*r),
        other => panic!("expected a number, got {other:?}"),
    }
}

/// CID to width from a `W` array, in both forms the format has: `c [w0 w1 ..]` and `c_first c_last w`.
fn parse_widths(items: &[Object]) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::new();
    let mut put = |cid: i64, w: f64| {
        let cid = u32::try_from(cid).expect("CID is a u32");
        assert!(out.insert(cid, w).is_none(), "CID {cid} has two widths");
    };
    let mut i = 0;
    while i < items.len() {
        let first = items[i].as_i64().expect("a W entry starts with a CID");
        match items.get(i + 1).expect("W entry is incomplete") {
            Object::Array(ws) => {
                for (k, w) in ws.iter().enumerate() {
                    put(first + k as i64, number(w));
                }
                i += 2;
            }
            last => {
                let last = last.as_i64().expect("range end is a CID");
                let w = number(items.get(i + 2).expect("range entry has a width"));
                for cid in first..=last {
                    put(cid, w);
                }
                i += 3;
            }
        }
    }
    out
}

/// What the PDF says about the one custom font of a document, read back through lopdf.
struct CidFont {
    dw: i64,
    widths: BTreeMap<u32, f64>,
    descriptor: lopdf::Dictionary,
    /// Inflated `FontFile2`.
    font_file: Vec<u8>,
    /// The `/Length1` of the `FontFile2` stream.
    length1: i64,
}

/// Follows Type0 -> `DescendantFonts` -> CIDFontType2 -> `FontDescriptor` -> `FontFile2`.
fn cid_font(pdf: &[u8]) -> CidFont {
    let doc = load(pdf);
    let type0: Vec<&lopdf::Dictionary> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            Object::Dictionary(d) if d.get(b"Subtype").and_then(|s| s.as_name()).map_or(false, |n| n == b"Type0") => {
                Some(d)
            }
            _ => None,
        })
        .collect();
    assert_eq!(type0.len(), 1, "exactly one Type0 font");
    let kids = resolve(&doc, type0[0].get(b"DescendantFonts").expect("DescendantFonts")).as_array().expect("array");
    assert_eq!(kids.len(), 1, "one descendant font");
    let cid = resolve(&doc, &kids[0]).as_dict().expect("descendant is a dictionary");
    assert_eq!(cid.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType2");
    let descriptor = resolve(&doc, cid.get(b"FontDescriptor").expect("FontDescriptor")).as_dict().expect("dict").clone();
    let Object::Stream(file) = resolve(&doc, descriptor.get(b"FontFile2").expect("FontFile2")) else {
        panic!("FontFile2 is not a stream")
    };
    CidFont {
        dw: cid.get(b"DW").expect("DW").as_i64().expect("DW is an integer"),
        widths: parse_widths(resolve(&doc, cid.get(b"W").expect("W")).as_array().expect("W is an array")),
        font_file: stream_bytes(file),
        length1: file.dict.get(b"Length1").expect("Length1").as_i64().expect("Length1 is an integer"),
        descriptor,
    }
}

fn dict_int(d: &lopdf::Dictionary, key: &str) -> i64 {
    d.get(key.as_bytes()).unwrap_or_else(|_| panic!("descriptor lacks /{key}")).as_i64().unwrap_or_else(|_| panic!("/{key} is not an integer"))
}

/// Expected `/W` of a document whose text is `text`: every used glyph and glyph 0, each at
/// `round(advance * 1000 / unitsPerEm)` where `advance` is what the font's `hmtx` stores (`spec.units` of the
/// design advance). Glyphs past `numberOfHMetrics` take the last full metric's advance.
fn expected_widths(spec: &FontSpec, text: &str) -> BTreeMap<u32, f64> {
    let count = spec.h_metrics.unwrap_or(spec.glyphs.len()).clamp(1, spec.glyphs.len());
    let mut gids: BTreeSet<u16> = text.chars().map(|c| spec.gid_of(c)).collect();
    gids.insert(G_NOTDEF);
    gids.into_iter()
        .map(|g| {
            let stored = spec.units(spec.glyphs[usize::from(g).min(count - 1)].advance).clamp(0, 65535);
            (u32::from(g), per_thousand(i64::from(stored), spec.units_per_em) as f64)
        })
        .collect()
}

#[test]
fn cid_widths_are_the_advances_scaled_to_1000_per_em_for_used_glyphs_and_glyph_0() {
    // Every glyph kind: BMP letters of different widths, a space, a composite, Cyrillic, CJK and (format 12) an
    // astral character. `.notdef` is not in the text and must be listed anyway.
    const TEXT: &str = "ABCDEWi \u{416}\u{4E2D}\u{1F600}\u{C4}";
    let mut cases = variants();
    for upm in [1000u16, 2048] {
        cases.push((format!("h_metrics 6, upm {upm}"), FontSpec { h_metrics: Some(6), units_per_em: upm, ..FontSpec::new() }));
    }
    for (label, spec) in cases {
        let cid = cid_font(&render(&spec, TEXT));
        assert_eq!(cid.dw, 1000, "{label}: DW");
        let want = expected_widths(&spec, TEXT);
        assert!(want.contains_key(&0), "{label}: expectation lists glyph 0");
        assert_eq!(cid.widths, want, "{label}: W");
    }
}

#[test]
fn glyph_zero_is_in_w_even_when_the_text_uses_only_other_glyphs() {
    for upm in [1000u16, 2048] {
        let spec = FontSpec { units_per_em: upm, ..FontSpec::new() };
        let cid = cid_font(&render(&spec, "B"));
        let want: BTreeMap<u32, f64> = [(0, 500.0), (u32::from(G_B), 650.0)].into_iter().collect();
        assert_eq!(cid.widths, want, "upm {upm}: the font's own design advances, 1/1000 em");
    }
}

/// Expected descriptor numbers, from the tables `FontSpec::build` writes and `truetype::parse`'s rules:
///
/// - Let `r(v) = round_half_up(v * 1000 / unitsPerEm)` with `v` the value as stored in the font (`spec.units`).
/// - `(asc, desc)` are `OS/2` sTypoAscender / sTypoDescender when the table exists and they are not both 0,
///   otherwise `hhea` ascender / descender. `Ascent = r(asc)`, `Descent = -|r(desc)|`.
/// - `CapHeight = r(sCapHeight)` when `OS/2` exists, has version >= 2 and sCapHeight > 0, else `Ascent`.
/// - `FontBBox = r(head.xMin, yMin, xMax, yMax)`, the extremes of the rectangle glyphs (all 0 with none).
/// - `ItalicAngle = round_half_up(post.italicAngle)` (a 16.16 fixed value; 0 with no `post`).
/// - `Flags = 32 (nonsymbolic) | 1 if post.isFixedPitch != 0 | 64 if ItalicAngle != 0`.
struct ExpectedDescriptor {
    ascent: i64,
    descent: i64,
    cap_height: i64,
    bbox: [i64; 4],
    italic_angle: i64,
    flags: i64,
}

fn expected_descriptor(spec: &FontSpec) -> ExpectedDescriptor {
    let upem = spec.units_per_em;
    let r = |v: i32| per_thousand(i64::from(v), upem);
    let has_os2 = spec.fs_type.is_some();
    let typo = (spec.units(spec.typo_metrics.0), spec.units(spec.typo_metrics.1));
    let hhea = (spec.units(spec.hhea_metrics.0), spec.units(spec.hhea_metrics.1));
    let (asc, desc) = if has_os2 && typo != (0, 0) { typo } else { hhea };
    let ascent = r(asc);
    let descent = -r(desc).abs();
    let cap = spec.units(spec.cap_height);
    let cap_height = if has_os2 && spec.os2_version >= 2 && cap > 0 { r(cap) } else { ascent };

    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for g in &spec.glyphs {
        if let Shape::Rect { x0: a, y0: b, x1: c, y1: d } = g.shape {
            x0 = x0.min(spec.units(i32::from(a)));
            y0 = y0.min(spec.units(i32::from(b)));
            x1 = x1.max(spec.units(i32::from(c)));
            y1 = y1.max(spec.units(i32::from(d)));
        }
    }
    if x0 > x1 {
        (x0, y0, x1, y1) = (0, 0, 0, 0);
    }

    let italic_angle = if spec.post { (f64::from(spec.italic_fixed) / 65536.0 + 0.5).floor() as i64 } else { 0 };
    let fixed_pitch = spec.post && spec.fixed_pitch != 0;
    let flags = 32 + i64::from(fixed_pitch) + if italic_angle != 0 { 64 } else { 0 };
    ExpectedDescriptor { ascent, descent, cap_height, bbox: [r(x0), r(y0), r(x1), r(y1)], italic_angle, flags }
}

fn descriptor_cases() -> Vec<(&'static str, FontSpec)> {
    vec![
        ("default", FontSpec::new()),
        // OS/2 typo metrics both 0: ascent and descent come from hhea; sCapHeight 0: CapHeight falls back to Ascent.
        ("hhea fallback", FontSpec { typo_metrics: (0, 0), hhea_metrics: (900, -250), cap_height: 0, ..FontSpec::new() }),
        // Only one of the two is 0: the OS/2 pair is still used.
        ("one typo metric 0", FontSpec { typo_metrics: (0, -230), hhea_metrics: (900, -250), ..FontSpec::new() }),
        ("no OS/2 and no post", FontSpec { hhea_metrics: (870, -230), ..FontSpec::minimal() }),
        (
            "italic and fixed pitch",
            FontSpec {
                typo_metrics: (850, -230),
                cap_height: 650,
                italic_fixed: -802_816, // -12.25 degrees
                fixed_pitch: 1,
                ..FontSpec::new()
            },
        ),
        ("rounds a positive angle up", FontSpec { italic_fixed: 573_440, ..FontSpec::new() }), // 8.75 degrees
        ("fixed pitch only", FontSpec { fixed_pitch: 1, ..FontSpec::new() }),
        // sCapHeight only counts from OS/2 version 2.
        ("OS/2 version 1", FontSpec { os2_version: 1, typo_metrics: (850, -230), cap_height: 650, ..FontSpec::new() }),
        ("descent stored positive", FontSpec { typo_metrics: (800, 230), ..FontSpec::new() }),
    ]
}

#[test]
fn font_descriptor_numbers_are_the_font_metrics_scaled_to_1000_per_em() {
    for upm in [1000u16, 2048] {
        for (label, base) in descriptor_cases() {
            let spec = FontSpec { units_per_em: upm, ..base };
            let d = cid_font(&render(&spec, "ABC")).descriptor;
            let want = expected_descriptor(&spec);
            let ctx = format!("{label}, upm {upm}");
            assert_eq!(dict_int(&d, "Ascent"), want.ascent, "{ctx}: Ascent");
            assert_eq!(dict_int(&d, "Descent"), want.descent, "{ctx}: Descent");
            assert_eq!(dict_int(&d, "CapHeight"), want.cap_height, "{ctx}: CapHeight");
            assert_eq!(dict_int(&d, "ItalicAngle"), want.italic_angle, "{ctx}: ItalicAngle");
            assert_eq!(dict_int(&d, "Flags"), want.flags, "{ctx}: Flags");
            let bbox: Vec<i64> = d
                .get(b"FontBBox")
                .expect("FontBBox")
                .as_array()
                .expect("FontBBox is an array")
                .iter()
                .map(|o| o.as_i64().expect("FontBBox holds integers"))
                .collect();
            assert_eq!(bbox, want.bbox.to_vec(), "{ctx}: FontBBox");
        }
    }
}

#[test]
fn font_file2_length1_is_the_inflated_length_of_the_stream() {
    for (label, spec) in variants() {
        let cid = cid_font(&render(&spec, MAPPED_TEXT));
        assert!(!cid.font_file.is_empty(), "{label}: FontFile2 has content");
        assert_eq!(cid.length1, cid.font_file.len() as i64, "{label}: Length1");
        assert_eq!(u32at(&cid.font_file, 0), 0x0001_0000, "{label}: the stream is a TrueType font");
    }
}

// ---------------------------------------------------------------------------------------------------------
// Layout bounds
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_font_with_only_zero_advances_still_breaks_a_long_run_into_lines() {
    let base = FontSpec::new();
    let glyphs: Vec<GlyphSpec> = base.glyphs.iter().map(|g| GlyphSpec { advance: 0, shape: g.shape.clone() }).collect();
    let spec = FontSpec { glyphs, ..base };
    assert!(spec.glyphs.iter().all(|g| g.advance == 0));

    // Size 1 is the smallest the renderer accepts. The text area is 495 pt wide, so a glyph counted as 1/1000 em
    // allows 495 000 glyphs per line. With zero advances taken literally the whole run would be one line.
    const PER_LINE: usize = 495_000;
    const REST: usize = 105_000;
    let pdf = doc_with(&spec, &"A".repeat(PER_LINE + REST), 1.0).render().expect("document renders");
    let lines = tj_glyphs(&pdf);
    assert!(lines.len() > 1, "{} glyphs of zero advance fit on one line", PER_LINE + REST);
    assert!(lines.iter().all(|l| l.len() <= PER_LINE), "no line holds more than {PER_LINE} glyphs");
    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), vec![PER_LINE, REST]);
    assert!(lines.concat().iter().all(|&g| g == G_A), "no glyph lost or invented");
}

// ---------------------------------------------------------------------------------------------------------
// Hostile table directories
// ---------------------------------------------------------------------------------------------------------

const ALIASED: [[u8; 4]; 4] = [*b"head", *b"hhea", *b"maxp", *b"hmtx"];

/// A valid font whose table directory is hostile. `head`, `hhea`, `maxp` and `hmtx` sit one after the other in a
/// single region followed by `pad` zero bytes, and each directory entry claims everything from its start to the
/// end of the region, so the claims overlap and each is far larger than the table's defined length. With
/// `hinting` set, `cvt `, `fpgm` and `prep` each claim the first `n` bytes of the same region.
fn aliased_font(spec: &FontSpec, pad: usize, hinting: Option<usize>) -> Vec<u8> {
    let built = spec.build();
    let sf = Sfnt::parse(&built);
    let mut region = Vec::new();
    let mut starts = Vec::new();
    for tag in ALIASED {
        starts.push((tag, region.len()));
        region.extend_from_slice(sf.get(&tag).expect("table"));
        while region.len() % 4 != 0 {
            region.push(0);
        }
    }
    region.resize(region.len() + pad, 0);

    let mut body = Vec::new();
    let mut entries: Vec<([u8; 4], usize, usize)> = Vec::new(); // tag, offset in body, claimed length
    for t in sf.tables.iter().filter(|t| !ALIASED.contains(&t.tag)) {
        entries.push((t.tag, body.len(), t.len));
        body.extend_from_slice(&built[t.offset..t.offset + t.len]);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    let base = body.len();
    body.extend_from_slice(&region);
    for (tag, start) in &starts {
        entries.push((*tag, base + start, region.len() - start));
    }
    if let Some(n) = hinting {
        assert!(n <= region.len());
        for tag in [*b"cvt ", *b"fpgm", *b"prep"] {
            entries.push((tag, base, n));
        }
    }
    entries.sort();

    let nt = entries.len() as u16;
    let (mut pow, mut sel) = (1u16, 0u16);
    while pow * 2 <= nt {
        pow *= 2;
        sel += 1;
    }
    let mut out = Vec::new();
    p32(&mut out, 0x0001_0000);
    p16(&mut out, nt);
    p16(&mut out, pow * 16);
    p16(&mut out, sel);
    p16(&mut out, nt * 16 - pow * 16);
    let dir_len = 12 + 16 * entries.len();
    for (tag, off, len) in &entries {
        out.extend_from_slice(tag);
        p32(&mut out, checksum(&body[*off..off + len]));
        p32(&mut out, (dir_len + off) as u32);
        p32(&mut out, *len as u32);
    }
    out.extend_from_slice(&body);
    out
}

fn render_font_bytes(font: Vec<u8>, text: &str) -> Vec<u8> {
    let mut d = Document::new();
    let id = d.add_font(font).expect("the hostile font is still a valid font");
    d.add_text(text, id, 12.0);
    d.render().expect("document renders")
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

/// The subset holds exactly its tables: the file is the directory plus every table padded to 4 bytes.
fn assert_no_bytes_beyond_the_tables(sub: &Sfnt, out: &[u8]) {
    let dir = 12 + 16 * sub.tables.len();
    let padded: usize = sub.tables.iter().map(|t| pad4(t.len)).sum();
    let exact: usize = sub.tables.iter().map(|t| t.len).sum();
    assert!(out.len() >= dir + exact && out.len() <= dir + padded, "{} bytes for tables of {exact}", out.len());
}

/// The subset cuts `head`, `hhea`, `maxp` and `hmtx` to the bytes the format defines (54, 36, 32 and
/// `4 * numberOfHMetrics + 2 * (numGlyphs - numberOfHMetrics)`), with the original contents.
fn assert_defined_lengths(spec: &FontSpec, built: &[u8], sub: &Sfnt) {
    let orig = Sfnt::parse(built);
    let n = spec.glyphs.len();
    let nhm = spec.h_metrics.unwrap_or(n);
    let hmtx_len = 4 * nhm + 2 * (n - nhm);
    for (tag, len) in [(b"head", 54), (b"hhea", 36), (b"maxp", 32), (b"hmtx", hmtx_len)] {
        assert_eq!(sub.rec(tag).expect("table").len, len, "{} length", String::from_utf8_lossy(tag));
    }
    for tag in [b"hhea", b"maxp", b"hmtx"] {
        assert_eq!(sub.get(tag), orig.get(tag), "{} is copied unchanged", String::from_utf8_lossy(tag));
    }
    // `head`: checkSumAdjustment (8..12) is cleared and indexToLocFormat (50..52) says long; the rest is as it was.
    let (sh, oh) = (sub.get(b"head").unwrap(), orig.get(b"head").unwrap());
    assert_eq!((&sh[..8], &sh[12..50], &sh[52..]), (&oh[..8], &oh[12..50], &oh[52..]));
}

#[test]
fn subset_cuts_head_hhea_maxp_and_hmtx_to_their_defined_lengths_when_the_directory_claims_more() {
    // `numberOfHMetrics` 5 of 13 glyphs: hmtx is 4 * 5 + 2 * 8 = 36 bytes, not what the directory claims.
    let spec = FontSpec { h_metrics: Some(5), ..FontSpec::new() };
    let built = spec.build();
    let font = aliased_font(&spec, 1 << 20, None);
    let claimed = Sfnt::parse(&font);
    for tag in ALIASED {
        assert!(claimed.rec(&tag).unwrap().len >= 1 << 20, "the directory claims over 1 MiB for {tag:?}");
    }

    let out = embedded(&render_font_bytes(font, "ABC")).font;
    let sub = Sfnt::parse(&out);
    assert_defined_lengths(&spec, &built, &sub);

    // Outlines for `.notdef` and A, B, C only, and one `loca` entry per glyph plus one.
    let kept: usize = [0usize, 1, 2, 3].iter().map(|&g| glyph_slices(&built)[g].len()).sum();
    assert_eq!(sub.rec(b"glyf").unwrap().len, kept);
    assert_eq!(sub.rec(b"loca").unwrap().len, (spec.glyphs.len() + 1) * 4);
    assert_no_bytes_beyond_the_tables(&sub, &out);
    assert!(out.len() < 4096, "subset is {} bytes; the directory's claims were not followed", out.len());
}

#[test]
fn aliased_hinting_tables_are_copied_as_claimed_and_the_other_tables_are_still_cut() {
    let spec = FontSpec { h_metrics: Some(5), ..FontSpec::new() };
    let built = spec.build();
    // Deliberately not a multiple of 4: the copy is padded in the subset but keeps its length.
    let hint_len = 100_002;
    let font = aliased_font(&spec, 1 << 20, Some(hint_len));
    let claimed = Sfnt::parse(&font);
    let out = embedded(&render_font_bytes(font.clone(), "ABC")).font;
    let sub = Sfnt::parse(&out);
    for tag in [b"cvt ", b"fpgm", b"prep"] {
        let name = String::from_utf8_lossy(tag);
        assert_eq!(sub.rec(tag).unwrap().len, hint_len, "{name} keeps the claimed length");
        assert_eq!(sub.get(tag), claimed.get(tag), "{name} holds the bytes the directory points at");
    }
    assert_defined_lengths(&spec, &built, &sub);
    assert_no_bytes_beyond_the_tables(&sub, &out);
    assert!(out.len() < 3 * pad4(hint_len) + 4096, "subset is {} bytes", out.len());
}

/// The font the wrapper tests load. It is the default synthetic font, so it carries no third-party licence.
/// Rewrite it with `PDFGEN_WRITE_FIXTURE=1 cargo test -p pdfgen-core --test fonts wrapper_fixture`.
#[test]
fn wrapper_fixture_font_is_up_to_date() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ffi/tests/fixtures/pdfgen-test.ttf");
    let built = FontSpec::new().build();
    if std::env::var_os("PDFGEN_WRITE_FIXTURE").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &built).unwrap();
    }
    let on_disk = std::fs::read(&path).expect("ffi/tests/fixtures/pdfgen-test.ttf exists");
    assert!(on_disk == built, "the fixture differs from FontSpec::new().build(); rerun with PDFGEN_WRITE_FIXTURE=1");
    Document::new().add_font(on_disk).expect("the wrapper fixture is an accepted font");
}
