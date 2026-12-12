//! SVG support: a parsed SVG is an immutable display list (`Svg`) that `Document::add_svg` draws as vector
//! graphics. See `docs/design/svg.md`.
//!
//! The modules: `xml` (a strict XML subset), `value` (attribute values), `path` (path data), `build` (the
//! element tree into the display list) and `emit` (the display list into content-stream operators).

mod build;
mod emit;
mod path;
mod value;
mod xml;

pub(crate) use emit::opacity;
pub(crate) use value::Matrix;

/// A colour as the HTML adapter's CSS reads it (a name of the 147 SVG 1.1 colours, `#rgb`, `#rrggbb` or
/// `rgb(r, g, b)` with numbers or percentages, clamped) as `0xRRGGBB`. `none`, `currentColor` and `url(...)` are errors.
pub(crate) fn parse_css_color(s: &str) -> Result<u32, String> {
    match value::parse_paint(s)? {
        value::Paint::Rgb(r, g, b) => {
            let c = |v: f64| (v * 255.0).round() as u32;
            Ok(c(r) << 16 | c(g) << 8 | c(b))
        }
        _ => Err(format!("\"{s}\" is not a colour")),
    }
}

use crate::snippet::escaped;
use crate::Error;
use std::sync::Arc;

/// Largest SVG input `Svg::parse` accepts.
pub const MAX_SVG_BYTES: usize = 8 << 20;
/// Deepest element nesting, counting `use` expansion; the root is level 1.
pub const MAX_SVG_DEPTH: usize = 32;
/// Most elements, counted after `use` expansion.
pub const MAX_SVG_ELEMENTS: usize = 100_000;
/// Most path segments (after arc splitting), counted after `use` expansion.
pub const MAX_SVG_SEGMENTS: usize = 1_000_000;
/// Most bytes of text drawn, counted after `use` expansion (a text used many times is counted each time).
pub const MAX_SVG_TEXT_BYTES: usize = 1 << 20;
/// Most elements in all the SVGs of one document together, counted as for one SVG (after `use` expansion).
///
/// A parsed SVG is held in memory as every element it expands to (about 240 bytes each), so the limits of one SVG
/// do not bound what a document of many holds: a 1 KB SVG that stays inside them can hold 7.5 MiB.
/// [`Document::try_add_svg`] and [`Document::add_html`] refuse an SVG that would pass this,
/// [`MAX_DOCUMENT_SVG_SEGMENTS`] or [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`].
///
/// [`Document::try_add_svg`]: crate::Document::try_add_svg
/// [`Document::add_html`]: crate::Document::add_html
pub const MAX_DOCUMENT_SVG_ELEMENTS: usize = 1_000_000;
/// Most path segments in all the SVGs of one document together, counted as for one SVG (after `use` expansion).
/// The segments of the clip regions are counted here too, and against [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`] as well.
pub const MAX_DOCUMENT_SVG_SEGMENTS: usize = 10_000_000;
/// Most clip-path segments in all the SVGs of one document together, counted after `use` expansion.
///
/// A path shares its segments among every use of it, but a clip is stored again, moved into the root coordinates,
/// for every element it clips, at 56 bytes a segment. That is a copy per use, so a few KB of SVG can hold hundreds
/// of MiB of them, and [`MAX_DOCUMENT_SVG_SEGMENTS`] alone would allow some 270 MiB (it counts a clip twice).
pub const MAX_DOCUMENT_SVG_CLIP_SEGMENTS: usize = 2_000_000;

/// What the SVGs of a document hold, against [`MAX_DOCUMENT_SVG_ELEMENTS`], [`MAX_DOCUMENT_SVG_SEGMENTS`] and
/// [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SvgHeld {
    pub elements: usize,
    pub segments: usize,
    pub clip_segments: usize,
}

impl SvgHeld {
    /// Fails with [`Error::BadSvg`] when `svg` on top of what is held would pass a cap. Nothing changes.
    pub(crate) fn check(&self, svg: &Svg) -> Result<(), Error> {
        let elements = self.elements.saturating_add(svg.doc.elements);
        let segments = self.segments.saturating_add(svg.doc.segments);
        let clips = self.clip_segments.saturating_add(svg.doc.clip_segments);
        if elements > MAX_DOCUMENT_SVG_ELEMENTS {
            return Err(Error::BadSvg(format!(
                "the document's SVGs would together hold {elements} elements after use expansion, more than the {MAX_DOCUMENT_SVG_ELEMENTS} allowed"
            )));
        }
        if segments > MAX_DOCUMENT_SVG_SEGMENTS {
            return Err(Error::BadSvg(format!(
                "the document's SVGs would together hold {segments} path segments after use expansion, more than the {MAX_DOCUMENT_SVG_SEGMENTS} allowed"
            )));
        }
        if clips > MAX_DOCUMENT_SVG_CLIP_SEGMENTS {
            return Err(Error::BadSvg(format!(
                "the document's SVGs would together hold {clips} clip path segments after use expansion, more than the {MAX_DOCUMENT_SVG_CLIP_SEGMENTS} allowed"
            )));
        }
        Ok(())
    }

    pub(crate) fn add(&mut self, svg: &Svg) {
        self.elements = self.elements.saturating_add(svg.doc.elements);
        self.segments = self.segments.saturating_add(svg.doc.segments);
        self.clip_segments = self.clip_segments.saturating_add(svg.doc.clip_segments);
    }

    /// Takes over what a page converted by `add_html` holds.
    pub(crate) fn absorb(&mut self, page: SvgHeld) {
        self.elements = self.elements.saturating_add(page.elements);
        self.segments = self.segments.saturating_add(page.segments);
        self.clip_segments = self.clip_segments.saturating_add(page.clip_segments);
    }
}

/// A parsed SVG: an immutable display list. Cloning shares it.
///
/// Build one with [`Svg::parse`] and add it to a document with [`Document::add_svg`](crate::Document::add_svg).
/// The accepted subset is strict: anything outside it fails at once with [`Error::BadSvg`], naming the feature
/// and the line.
#[derive(Debug, Clone)]
pub struct Svg {
    doc: Arc<build::Doc>,
}

impl Svg {
    /// Parses SVG text (UTF-8, at most [`MAX_SVG_BYTES`] bytes).
    ///
    /// Fails with [`Error::BadSvg`] (the message carries a line number) for malformed XML, an element,
    /// attribute or value outside the supported subset, a coordinate whose magnitude passes 32767, or a limit
    /// ([`MAX_SVG_DEPTH`], [`MAX_SVG_ELEMENTS`], [`MAX_SVG_SEGMENTS`], [`MAX_SVG_TEXT_BYTES`]).
    pub fn parse(data: &[u8]) -> Result<Svg, Error> {
        if data.len() > MAX_SVG_BYTES {
            return Err(Error::BadSvg(format!("the svg is {} bytes, more than {MAX_SVG_BYTES}", data.len())));
        }
        let root = xml::parse(data, MAX_SVG_DEPTH, MAX_SVG_ELEMENTS).map_err(|m| Error::BadSvg(escaped(m)))?;
        let doc = build::build(&root).map_err(|m| Error::BadSvg(escaped(m)))?;
        Ok(Svg { doc: Arc::new(doc) })
    }

    /// The width of the root viewport in points (before the block's own width scales it).
    pub fn width(&self) -> f32 {
        self.doc.width as f32
    }

    /// The height of the root viewport in points.
    pub fn height(&self) -> f32 {
        self.doc.height as f32
    }

    /// The root viewport in points at full precision, for layout.
    pub(crate) fn size(&self) -> (f64, f64) {
        (self.doc.width, self.doc.height)
    }

    /// A bit `1 << Font::index()` for each built-in face beyond the first four that an item's text is drawn in: the
    /// faces whose font objects the page needs besides the four every file holds.
    pub(crate) fn text_faces(&self) -> u16 {
        self.doc.items.iter().fold(0, |m, i| match &i.shape {
            build::Shape::Text { font, .. } if font.index() >= 4 => m | 1 << font.index(),
            _ => m,
        })
    }

    /// Whether any item is text, which is drawn in a built-in face.
    pub(crate) fn has_text(&self) -> bool {
        self.doc.items.iter().any(|i| matches!(i.shape, build::Shape::Text { .. }))
    }

    /// The content-stream operators that open the box at `(x, y)` (bottom left) of `w` x `h` points, and the
    /// matrix from the SVG's root user space to the page, which a gradient's pattern needs.
    pub(crate) fn open(&self, x: f64, y: f64, w: f64, h: f64) -> Result<(String, Matrix), String> {
        emit::open(&self.doc, x, y, w, h)
    }

    /// Writes every item's operators through `put`, which appends them (and checks the content cap). An item
    /// is handed over in pieces of about 64 KiB, so `buf` stays that small however long a path is.
    /// `gs` maps a (fill, stroke) opacity pair, in ten-thousandths, to its `/GS` number minus one; `pat` maps
    /// the dictionary of a pattern (a gradient painted with the page matrix) to its `/P` number minus one;
    /// `boxm` is the matrix `open` returned.
    pub(crate) fn emit<E>(
        &self,
        boxm: &Matrix,
        buf: &mut String,
        gs: &mut impl FnMut(u16, u16) -> Result<usize, E>,
        pat: &mut impl FnMut(&str) -> Result<usize, E>,
        mut put: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        for item in &self.doc.items {
            buf.clear();
            emit::item(item, boxm, buf, gs, &mut |g, m| pat(&emit::pattern_dict(g, m)), &mut put)?;
            put(buf)?;
        }
        Ok(())
    }
}
