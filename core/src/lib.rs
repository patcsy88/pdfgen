//! Minimal PDF report generation: wrapped text, fonts, tables, images (raw RGB/gray and JPEG), SVG vector graphics,
//! annotations (highlights, underlines, strike-outs and notes), interactive form fields, explicit page breaks, and an
//! HTML/CSS front end (`Document::add_html`) that builds all of these blocks from a documented subset of HTML.
//!
//! Text uses the twelve Latin faces of the PDF base 14 (Helvetica, Courier and Times, each regular, bold, oblique or
//! italic, and bold oblique or bold italic) with WinAnsi encoding
//! (ASCII and Latin-1; other characters render as `?`), or a TrueType font added with `Document::add_font`.
//! The base-14 faces are not embedded; their widths and descriptor metrics come from the Adobe core-14 AFM
//! files vendored in `core/afm/`. An added font is subset to the glyphs used and embedded, and any character
//! it has a glyph for is written as that glyph and mapped back to Unicode for copying and searching.
//! There is no text shaping: no kerning, ligatures, bidirectional text or complex-script support.
//!
//! A document can be encrypted with passwords and permissions (`Document::set_encryption`): AES-256, standard security
//! handler revision 6. An encrypted file is different on every render, since its key, salts and IVs are random.

mod crypt;
mod fontdata;
mod forms;
mod html;
mod icc;
mod png;
mod snippet;
mod svg;
mod tagged;
mod truetype;

/// Largest font file `Document::add_font` accepts.
pub use truetype::MAX_FONT_BYTES;
pub use svg::{
    Svg, MAX_DOCUMENT_SVG_CLIP_SEGMENTS, MAX_DOCUMENT_SVG_ELEMENTS, MAX_DOCUMENT_SVG_SEGMENTS, MAX_SVG_BYTES, MAX_SVG_DEPTH, MAX_SVG_ELEMENTS,
    MAX_SVG_SEGMENTS,
};
pub use forms::{
    AnnotKind, ButtonAction, Field, FieldKind, MAX_ANNOTS_PER_BLOCK, MAX_ANNOT_CONTENTS_BYTES, MAX_CAPTION_BYTES, MAX_DROPDOWN_OPTIONS, MAX_FIELD_EXPORT_BYTES, MAX_FIELD_NAME_BYTES,
    MAX_FIELD_VALUE_BYTES, MAX_OPTION_BYTES, MAX_RADIO_BUTTONS, MAX_TOOLTIP_BYTES,
};
pub use crypt::{Encryption, EncryptionLevel, Permissions, MAX_PASSWORD_BYTES};

use crypt::Crypt;
use fontdata::Metrics;
use tagged::{Rec, Sk, NONE};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

const PAGE_W: f32 = 595.0;
const PAGE_H: f32 = 842.0;
const MARGIN: f32 = 50.0;
const CELL_PAD: f32 = 4.0;
const LEADING: f32 = 1.2;
/// Largest font size `render` accepts. A line is `size * LEADING` tall, so this keeps every coordinate
/// written to a content stream well inside the +-32767 limit that PDF consumers implement (ISO 32000-2 Annex C).
const MAX_FONT_SIZE: f32 = 1000.0;
/// Largest x coordinate `render` lets a table reach.
const MAX_COORD: f32 = 32767.0;
/// Most columns a table may have. Every row draws a rectangle per column, empty cells included, so without a
/// bound a few thousand columns and a long run of empty rows fill `MAX_CONTENT_BYTES` from a few KB of input.
const MAX_COLUMNS: usize = 256;
/// Smallest text or table font size `render` accepts. Without a lower bound a tiny size puts a whole input
/// on one line, and the per-line work (and the page count a tall line needs) is no longer bounded by the input.
const MIN_FONT_SIZE: f32 = 1.0;
/// Ceiling and default of [`Limits::max_pages`]: most pages `render` lays out before failing with [`Error::TooLarge`].
const MAX_PAGES: usize = 10_000;
/// Ceiling and default of [`Limits::max_content_bytes`]: most bytes of uncompressed page content, image data and
/// font data `render` lays out before failing with [`Error::TooLarge`].
const MAX_CONTENT_BYTES: usize = 256 << 20;
/// Ceiling and default of [`Limits::max_fonts`]: most fonts one document holds.
const MAX_FONTS: usize = 64;
/// Most distinct (fill, stroke) opacity pairs the SVGs of one document use; each is one `ExtGState` object.
const MAX_EXTGSTATES: usize = 256;
/// Most distinct gradient patterns one document may hold; each is one object.
const MAX_PATTERNS: usize = 4096;
/// Resource number of the first added font on a page (`/F5`); `/F1` to `/F4` are the four built-in faces every file
/// holds and the other eight are `/FS4` to `/FS11` (see [`FontRes`]).
const CUSTOM_FONT_FIRST: usize = 5;
// The xref writes every offset in the 10 digits the format fixes, so a file may not reach 10^10 bytes (`MAX_FILE_BYTES`,
// refused by `Writer::finish`). The output is the deflated page content plus the image data and the font files text
// used, all counted against `MAX_CONTENT_BYTES` (deflate grows incompressible input by well under 1%), plus the
// objects around them: a dictionary and an xref entry for each image, font and page, of which only part is charged,
// so a document of many tiny images writes several times what it is charged. The assertion keeps the charged part
// far below 10^10, and `finish` refuses what still gets there.
const MAX_FILE_BYTES: u64 = 10_000_000_000;
const _: () = assert!(MAX_CONTENT_BYTES as u64 * 2 < MAX_FILE_BYTES);

/// Resource limits of one [`Document`], set with [`Document::set_limits`]. A limit can be set to any value
/// from its floor up to its ceiling, including one above its current value, but never above the ceiling:
/// [`Limits::CEILING`] holds the highest value of each, which is also the default. The ceilings keep the
/// file under the 10^10 bytes the xref table can address and bound the work `render` and `add_font` do.
///
/// `Limits` is `non_exhaustive`, so a later release can add a limit: build one from `Limits::default()` and
/// assign the fields to change.
///
/// ```
/// # use pdfgen_core::{Document, Limits};
/// let mut limits = Limits::default();
/// limits.max_pages = 100;
/// limits.max_content_bytes = 8 << 20;
/// let mut doc = Document::new();
/// doc.set_limits(limits).unwrap();
/// assert_eq!(doc.limits().max_pages, 100);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most pages `render` lays out (1 to 10 000); more fails with [`Error::TooLarge`].
    pub max_pages: usize,
    /// Most bytes of uncompressed page content, image data and the font files text used, counted together
    /// (1 to 256 MiB); more fails `render` with [`Error::TooLarge`]. The embedded subsets of the fonts used are
    /// held to the same cap on their own sum, not added to the first total. The font files a document holds
    /// may not pass it either: `add_font` fails with [`Error::BadFont`].
    /// `add_html` and `add_png` refuse a PNG that would decode to more than this leaves after the image data the
    /// document already holds.
    pub max_content_bytes: usize,
    /// Most columns of a table (1 to 256); more fails `render` with [`Error::BadDimension`].
    pub max_columns: usize,
    /// Most fonts `add_font` accepts (0 to 64); more fails with [`Error::BadFont`].
    pub max_fonts: usize,
    /// Largest font file `add_font` accepts (1 byte to 16 MiB); a larger one fails with [`Error::BadFont`].
    pub max_font_file_bytes: usize,
}

impl Limits {
    /// The highest value of every limit, and the default.
    pub const CEILING: Limits = Limits {
        max_pages: MAX_PAGES,
        max_content_bytes: MAX_CONTENT_BYTES,
        max_columns: MAX_COLUMNS,
        max_fonts: MAX_FONTS,
        max_font_file_bytes: MAX_FONT_BYTES,
    };

    /// Fails with [`Error::BadLimit`] unless every field is between its floor and its ceiling.
    fn check(&self) -> Result<(), Error> {
        let one = |name: &str, v: usize, min: usize, max: usize| {
            if v < min || v > max {
                Err(Error::BadLimit(format!("{name} must be between {min} and {max}, got {v}")))
            } else {
                Ok(())
            }
        };
        one("max_pages", self.max_pages, 1, Limits::CEILING.max_pages)?;
        one("max_content_bytes", self.max_content_bytes, 1, Limits::CEILING.max_content_bytes)?;
        one("max_columns", self.max_columns, 1, Limits::CEILING.max_columns)?;
        one("max_fonts", self.max_fonts, 0, Limits::CEILING.max_fonts)?;
        one("max_font_file_bytes", self.max_font_file_bytes, 1, Limits::CEILING.max_font_file_bytes)
    }
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::CEILING
    }
}

/// Page size and margins of a [`Document`], set with [`Document::set_page`]. The default is A4 (595 x 842 pt)
/// with 50 pt margins on every side, which is what every document used before the page could be set.
///
/// All values are in points (1/72 inch). The page is `width` by `height`; text, tables, images, SVGs and form
/// fields are laid out inside the text area, the page less the four margins. A page is
/// [`PageSetup::MIN_SIDE`] to [`PageSetup::MAX_SIDE`] points on each side, a margin is 0 or more, and the text
/// area is at least [`PageSetup::MIN_TEXT_AREA`] points wide and tall.
///
/// `PageSetup` is `non_exhaustive`: build one from `PageSetup::default()` and assign the fields to change.
///
/// ```
/// # use pdfgen_core::{Document, PageSetup};
/// let mut page = PageSetup::default();
/// page.width = 612.0; // US Letter
/// page.height = 792.0;
/// page.margin_left = 72.0;
/// let mut doc = Document::new();
/// doc.set_page(page).unwrap();
/// assert_eq!(doc.page().width, 612.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PageSetup {
    /// Page width in points.
    pub width: f32,
    /// Page height in points.
    pub height: f32,
    /// Distance from the top edge to the first line of a page.
    pub margin_top: f32,
    /// Distance from the right edge to the right edge of the text area.
    pub margin_right: f32,
    /// Distance from the bottom edge to the lowest point a block may reach.
    pub margin_bottom: f32,
    /// Distance from the left edge to the left edge of every block.
    pub margin_left: f32,
}

impl PageSetup {
    /// Smallest page side, in points (1 inch).
    pub const MIN_SIDE: f32 = 72.0;
    /// Largest page side, in points (200 inches, the largest page ISO 32000-2 Annex C asks every consumer to handle).
    pub const MAX_SIDE: f32 = 14_400.0;
    /// Smallest width and height of the text area, in points.
    pub const MIN_TEXT_AREA: f32 = 36.0;

    /// Width of the text area.
    pub(crate) fn text_w(&self) -> f32 {
        self.width - self.margin_left - self.margin_right
    }

    /// Height of the text area.
    pub(crate) fn text_h(&self) -> f32 {
        self.height - self.margin_top - self.margin_bottom
    }

    /// Largest text size `render` accepts: one line (`size * LEADING`) exactly fills the text area of a page, and
    /// never more than [`MAX_FONT_SIZE`], which keeps every coordinate well inside the +-32767 limit on a large page.
    /// Table font sizes keep [`MAX_FONT_SIZE`]; a row too tall for a page fails with [`Error::RowTooTall`].
    pub(crate) fn max_text_size(&self) -> f32 {
        (self.text_h() / LEADING).min(MAX_FONT_SIZE)
    }

    /// Fails with [`Error::BadDimension`] unless the page and margins are in range.
    fn check(&self) -> Result<(), Error> {
        for (name, v) in [("width", self.width), ("height", self.height)] {
            if !(v.is_finite() && (Self::MIN_SIDE..=Self::MAX_SIDE).contains(&v)) {
                return Err(Error::BadDimension(format!(
                    "page {name} must be between {} and {} pt, got {v}",
                    Self::MIN_SIDE,
                    Self::MAX_SIDE
                )));
            }
        }
        for (name, v) in [("top", self.margin_top), ("right", self.margin_right), ("bottom", self.margin_bottom), ("left", self.margin_left)] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(Error::BadDimension(format!("{name} margin must be 0 or more, got {v}")));
            }
        }
        for (name, v) in [("width", self.text_w()), ("height", self.text_h())] {
            if !(v >= Self::MIN_TEXT_AREA) {
                return Err(Error::BadDimension(format!(
                    "the text area is {v} pt {name} after the margins, less than {} pt",
                    Self::MIN_TEXT_AREA
                )));
            }
        }
        Ok(())
    }
}

impl Default for PageSetup {
    fn default() -> PageSetup {
        PageSetup { width: PAGE_W, height: PAGE_H, margin_top: MARGIN, margin_right: MARGIN, margin_bottom: MARGIN, margin_left: MARGIN }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Raw pixel buffer length does not match width * height * channels.
    BadImageData(String),
    /// JPEG stream could not be parsed or uses an unsupported colour model.
    BadJpeg(String),
    /// PNG stream could not be parsed or uses an unsupported feature.
    BadPng(String),
    /// Table has no columns, or a row has more cells than columns.
    BadTable(String),
    /// A table row is taller than a full page, or taller than a page together with the table header.
    RowTooTall,
    /// A font size, column width or image width is NaN, infinite, not positive, or above its limit, or a
    /// column width leaves no room inside its cell padding.
    BadDimension(String),
    /// The document would exceed `MAX_PAGES` (10 000) pages, or `MAX_CONTENT_BYTES` (256 MiB) bytes of
    /// uncompressed page content, image data and font data (the files of the added fonts text uses, and
    /// the subsets written from them), or the SVGs use more than 256 distinct pairs of fill and stroke opacity.
    TooLarge(String),
    /// An added font is not a usable TrueType font (wrong format, a required or duplicate table, an
    /// out-of-range offset, an `OS/2` licence that forbids embedding or subsetting), or exceeds a font limit.
    /// `render` returns it too for a `FontId` this document does not hold and for a used font whose glyph
    /// data turns out to be malformed when subsetting.
    BadFont(String),
    /// A value passed to `Document::set_limits` is below its floor or above its ceiling, or the fonts the
    /// document already holds do not fit the new limits.
    BadLimit(String),
    /// A value passed to `Document::set_metadata` is not valid: an empty text field, a text field over
    /// `MAX_METADATA_FIELD_BYTES` (64 KiB) or with a Unicode control character (C0, DEL and C1) other than TAB,
    /// LF and CR or with U+FFFE or U+FFFF, a language that is not a BCP 47 shape, or an impossible [`Timestamp`]
    /// or date string.
    BadMetadata(String),
    /// A value passed to `Document::set_header_footer` is not valid: a slot that is empty (use `None`), over
    /// `MAX_HEADER_FOOTER_SLOT_BYTES` (1024) bytes, with a control character (C0, DEL or C1) other than TAB, or
    /// with a `{` or `}` that is not `{page}`, `{pages}`, `{{` or `}}`; a size outside 1 to 20; a first page
    /// number above `MAX_FIRST_PAGE_NUMBER` (1 000 000); or an added font this document does not hold.
    BadHeaderFooter(String),
    /// A [`Link`] is not valid: a `link_last` target that is not a printable-ASCII `http`, `https` or `mailto`
    /// URI of 1 to `MAX_URI_BYTES` (2048) bytes or an anchor name of 1 to `MAX_ANCHOR_NAME_BYTES` (64) bytes of
    /// `A-Z a-z 0-9 . _ -`; no block, or no text, image or svg block, to link; a block that is already a link. `render`
    /// returns it too for a bad or repeated anchor name and for a link to an anchor that is never added.
    BadLink(String),
    /// A bookmark is not valid, found by `render`: an empty title, a title over `MAX_BOOKMARK_TITLE_BYTES` (1024)
    /// bytes or with a control character other than TAB, LF and CR, a level outside 1 to 8, or a level more than
    /// one deeper than the bookmark before it (the first is 1).
    BadBookmark(String),
    /// An [`Svg`] is not valid: malformed XML, an element, attribute or value outside the supported subset, a
    /// number to write beyond 32767 in magnitude, or a limit ([`MAX_SVG_BYTES`], [`MAX_SVG_DEPTH`],
    /// [`MAX_SVG_ELEMENTS`], [`MAX_SVG_SEGMENTS`]). The message names the feature and the line. `render` returns it
    /// too when the box the viewBox is mapped into needs a coordinate beyond 32767. [`Document::try_add_svg`] returns
    /// it for an SVG that would take all the SVGs of the document past [`MAX_DOCUMENT_SVG_ELEMENTS`],
    /// [`MAX_DOCUMENT_SVG_SEGMENTS`] or [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`], with the total in the message and no
    /// line.
    BadSvg(String),
    /// A document in PDF/A mode ([`Document::set_pdfa`]) holds something that cannot be a PDF/A-4 file: a text
    /// block or table in a built-in face, a header or footer band in a built-in face, an SVG with text, or a
    /// character that the added font used for it has no glyph for (PDF/A forbids the `.notdef` glyph, which a
    /// missing character would be written as). The message names the block (its zero-based position among the
    /// blocks added, and its kind) or the band, and the character.
    BadPdfa(String),
    /// A document in PDF/UA mode ([`Document::set_pdfua`]) holds something that cannot be a PDF/UA-2 file, or a
    /// role is not valid. `render` returns it for text or a table in a built-in face, a header or footer band in a
    /// built-in face, an SVG with text, a missing title or language, an image or SVG with neither alternative
    /// text nor a decorative mark, a heading level that skips (the first is H1) or a heading with no text, a link
    /// on a block with no text or alternative text (or a decorative one), and a character that the added font used
    /// for it has no glyph for. `heading_last`, `alt_last` and `artifact_last` return it for a level outside 1 to
    /// 6, alternative text that is empty, blank, over [`MAX_ALT_BYTES`] bytes or has a control character, no
    /// block, a block of the wrong kind, or a block that already has a role. The message names the block (its
    /// zero-based position among the blocks added, and its kind) or the band.
    BadPdfUa(String),
    /// An annotation passed to `Document::annotate_last` is not valid: no block, a block of the wrong kind (text
    /// markup needs a text block with some text; a note needs text, an image or an svg), a block that already has
    /// that kind of annotation or [`MAX_ANNOTS_PER_BLOCK`] annotations, or contents that are blank, not 1 to
    /// [`MAX_ANNOT_CONTENTS_BYTES`] bytes, or hold a control character other than TAB, LF and CR.
    BadAnnotation(String),
    /// A [`Field`] is not valid, found by `render` before layout: a name that is not 1 to [`MAX_FIELD_NAME_BYTES`]
    /// bytes of printable ASCII without `.`, a name used twice (radio buttons share their group, which is the
    /// name), a text value over [`MAX_FIELD_VALUE_BYTES`] or with a control character or a line break in a
    /// single-line field, a bad export value, a group with two selected buttons, over [`MAX_RADIO_BUTTONS`]
    /// buttons or buttons that disagree on `required` or `read_only`, a drop-down with no option, over
    /// [`MAX_DROPDOWN_OPTIONS`], an option outside 1 to [`MAX_OPTION_BYTES`] bytes or repeated, or `selected` out of
    /// range, a tooltip outside 1 to [`MAX_TOOLTIP_BYTES`] bytes, or a size outside its range (text field and
    /// drop-down 8 to 495 by 8 to 700 pt; check box and radio button a square of 8 to 100 pt). The message names the
    /// block and the field.
    BadField(String),
    /// An HTML page passed to `Document::add_html` is outside the supported subset or malformed: an element, attribute,
    /// CSS property or value, entity or image source that is not accepted, an inline format that covers only part of a
    /// paragraph, a nesting or size limit, or an SVG, JPEG, link, alternative text or metadata value in the page that
    /// is not valid. The message starts with the line of the page (`line 12: ...`) and names the feature. The
    /// document is unchanged.
    BadHtml(String),
    /// The passwords or permissions passed to `Document::set_encryption` would leave the file unprotected, or a
    /// password is not usable: a password over [`MAX_PASSWORD_BYTES`] bytes or with a control character (C0, DEL
    /// or C1, NUL included); an empty user password with permissions that are not restricted; restricted
    /// permissions with an owner password that is empty or equal to the user password (see [`Encryption`]). The
    /// message says which rule and why, and holds no password. `render` returns it too if the operating system
    /// gives no random bytes for the key. (Encryption in PDF/A mode is [`Error::BadPdfa`].)
    BadEncryption(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadImageData(m) => write!(f, "bad image data: {m}"),
            Error::BadJpeg(m) => write!(f, "bad jpeg: {m}"),
            Error::BadPng(m) => write!(f, "bad png: {m}"),
            Error::BadTable(m) => write!(f, "bad table: {m}"),
            Error::RowTooTall => write!(f, "table row taller than a page (together with the header)"),
            Error::BadDimension(m) => write!(f, "bad dimension: {m}"),
            Error::TooLarge(m) => write!(f, "document too large: {m}"),
            Error::BadFont(m) => write!(f, "bad font: {m}"),
            Error::BadLimit(m) => write!(f, "bad limit: {m}"),
            Error::BadMetadata(m) => write!(f, "bad metadata: {m}"),
            Error::BadHeaderFooter(m) => write!(f, "bad header/footer: {m}"),
            Error::BadLink(m) => write!(f, "bad link: {m}"),
            Error::BadBookmark(m) => write!(f, "bad bookmark: {m}"),
            Error::BadSvg(m) => write!(f, "bad svg: {m}"),
            Error::BadPdfa(m) => write!(f, "bad pdfa: {m}"),
            Error::BadPdfUa(m) => write!(f, "bad pdfua: {m}"),
            Error::BadAnnotation(m) => write!(f, "bad annotation: {m}"),
            Error::BadField(m) => write!(f, "bad field: {m}"),
            Error::BadHtml(m) => write!(f, "bad html: {m}"),
            Error::BadEncryption(m) => write!(f, "bad encryption: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// Most UTF-8 bytes of one text field of [`Metadata`].
pub const MAX_METADATA_FIELD_BYTES: usize = 64 << 10;

/// A calendar date and time with a UTC offset, for [`Metadata::created`] and [`Metadata::modified`].
/// There is no sub-second precision. Build one with [`Timestamp::new`] or [`Timestamp::parse`]; both
/// check that the date exists.
///
/// ```
/// # use pdfgen_core::Timestamp;
/// let t = Timestamp::parse("2026-11-29T14:45:26+08:00").unwrap();
/// assert_eq!(t, Timestamp::new(2026, 11, 29, 14, 45, 26, 480).unwrap());
/// assert!(Timestamp::parse("2026-02-29T00:00:00Z").is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    offset_minutes: i16,
}

impl Timestamp {
    /// `year` is 1 to 9999, `month` 1 to 12, `day` a day that exists in that month (leap years included),
    /// `hour` 0 to 23, `minute` and `second` 0 to 59, `offset_minutes` the offset from UTC, -1439 to 1439.
    ///
    /// Fails with [`Error::BadMetadata`] otherwise.
    pub fn new(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8, offset_minutes: i16) -> Result<Timestamp, Error> {
        let bad = |m: String| Err(Error::BadMetadata(m));
        if !(1..=9999).contains(&year) {
            return bad(format!("year must be 1 to 9999, got {year}"));
        }
        if !(1..=12).contains(&month) {
            return bad(format!("month must be 1 to 12, got {month}"));
        }
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day < 1 || day > days {
            return bad(format!("day must be 1 to {days} in {year}-{month:02}, got {day}"));
        }
        if hour > 23 || minute > 59 || second > 59 {
            return bad(format!("time {hour}:{minute}:{second} does not exist"));
        }
        if !(-1439..=1439).contains(&offset_minutes) {
            return bad(format!("offset must be -1439 to 1439 minutes, got {offset_minutes}"));
        }
        Ok(Timestamp { year, month, day, hour, minute, second, offset_minutes })
    }

    /// Parses `YYYY-MM-DDTHH:MM:SS` followed by `Z`, `+HH:MM` or `-HH:MM`. No fractions and no other forms.
    ///
    /// Fails with [`Error::BadMetadata`] if `s` has another shape or names a date or offset [`Timestamp::new`]
    /// rejects.
    pub fn parse(s: &str) -> Result<Timestamp, Error> {
        let b = s.as_bytes();
        let shape = |ok: bool| if ok { Ok(()) } else { Err(Error::BadMetadata(format!("{s:?} is not YYYY-MM-DDTHH:MM:SS followed by Z or +HH:MM or -HH:MM"))) };
        shape(b.len() == 20 || b.len() == 25)?;
        let digits = |from: usize, n: usize| -> Option<u32> {
            b[from..from + n].iter().try_fold(0u32, |a, &c| c.is_ascii_digit().then(|| a * 10 + (c - b'0') as u32))
        };
        let sep = |i: usize, c: u8| b[i] == c;
        shape(sep(4, b'-') && sep(7, b'-') && sep(10, b'T') && sep(13, b':') && sep(16, b':'))?;
        let (y, mo, d, h, mi, se) = (digits(0, 4), digits(5, 2), digits(8, 2), digits(11, 2), digits(14, 2), digits(17, 2));
        let offset = if b.len() == 20 {
            shape(b[19] == b'Z')?;
            Some(0i32)
        } else {
            shape((b[19] == b'+' || b[19] == b'-') && sep(22, b':'))?;
            match (digits(20, 2), digits(23, 2)) {
                (Some(oh), Some(om)) if om < 60 => {
                    let m = (oh * 60 + om) as i32;
                    Some(if b[19] == b'-' { -m } else { m })
                }
                _ => None,
            }
        };
        match (y, mo, d, h, mi, se, offset) {
            (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se), Some(o)) => {
                Timestamp::new(y as u16, mo as u8, d as u8, h as u8, mi as u8, se as u8, o as i16)
            }
            _ => shape(false).map(|_| unreachable!()),
        }
    }

    /// `(sign, hours, minutes)` of the offset.
    fn offset_parts(&self) -> (char, i16, i16) {
        let o = self.offset_minutes;
        (if o < 0 { '-' } else { '+' }, o.abs() / 60, o.abs() % 60)
    }

    /// `2026-11-29T14:45:26+08:00`, or `...Z` for a zero offset (XMP).
    fn to_xmp(&self) -> String {
        let mut s = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second);
        if self.offset_minutes == 0 {
            s.push('Z');
        } else {
            let (sign, h, m) = self.offset_parts();
            s.push_str(&format!("{sign}{h:02}:{m:02}"));
        }
        s
    }

    /// `D:20261129144526+08'00`, or `D:...Z` for a zero offset (PDF date string).
    fn to_pdf(&self) -> String {
        let mut s = format!("D:{:04}{:02}{:02}{:02}{:02}{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second);
        if self.offset_minutes == 0 {
            s.push('Z');
        } else {
            let (sign, h, m) = self.offset_parts();
            s.push_str(&format!("{sign}{h:02}'{m:02}"));
        }
        s
    }
}

/// Document properties of one [`Document`], set with [`Document::set_metadata`]. Every field is optional and
/// none has a default: a document that sets nothing renders exactly as before, and no value comes from the
/// clock or the environment.
///
/// Text fields are not empty, at most [`MAX_METADATA_FIELD_BYTES`] bytes of UTF-8, and hold no Unicode control
/// character (C0, DEL and C1) other than TAB, LF and CR and no U+FFFE or U+FFFF. `language` is a BCP 47 shape
/// (`[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*`, at most 35 characters), not checked against the registry.
///
/// `render` writes the fields to an XMP metadata stream; `created` and `modified` also go to the `/Info`
/// dictionary, and `language` to the catalog's `/Lang`. In PDF/A mode ([`Document::set_pdfa`]) the XMP stream
/// is written even with no metadata, and there is no `/Info` dictionary: the dates are in the XMP only.
///
/// `Metadata` is `non_exhaustive`: build one from `Metadata::default()` and assign the fields.
///
/// ```
/// # use pdfgen_core::{Document, Metadata, Timestamp};
/// let mut meta = Metadata::default();
/// meta.title = Some("Quarterly report".into());
/// meta.language = Some("en-GB".into());
/// meta.created = Some(Timestamp::parse("2026-11-29T14:45:26+08:00").unwrap());
/// let mut doc = Document::new();
/// doc.set_metadata(meta).unwrap();
/// assert_eq!(doc.metadata().title.as_deref(), Some("Quarterly report"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metadata {
    /// The document title (`dc:title`).
    pub title: Option<String>,
    /// The author (`dc:creator`).
    pub author: Option<String>,
    /// The subject or description (`dc:description`).
    pub subject: Option<String>,
    /// Keywords as one string (`pdf:Keywords`).
    pub keywords: Option<String>,
    /// The tool that made the source content (`xmp:CreatorTool`).
    pub creator: Option<String>,
    /// The library that wrote the PDF (`pdf:Producer`).
    pub producer: Option<String>,
    /// The document language as a BCP 47 tag (`dc:language`, catalog `/Lang`).
    pub language: Option<String>,
    /// When the document was created (`/CreationDate`, `xmp:CreateDate`).
    pub created: Option<Timestamp>,
    /// When the document was last modified (`/ModDate`, `xmp:ModifyDate`, `xmp:MetadataDate`).
    pub modified: Option<Timestamp>,
}

impl Metadata {
    fn is_empty(&self) -> bool {
        *self == Metadata::default()
    }

    /// Checks every field. [`Timestamp`] values are valid by construction.
    fn check(&self) -> Result<(), Error> {
        let texts = [("title", &self.title), ("author", &self.author), ("subject", &self.subject), ("keywords", &self.keywords), ("creator", &self.creator), ("producer", &self.producer)];
        for (name, v) in texts {
            if let Some(s) = v {
                check_meta_text(name, s)?;
            }
        }
        if let Some(l) = &self.language {
            check_language(l)?;
        }
        Ok(())
    }
}

fn check_meta_text(name: &str, s: &str) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadMetadata(format!("{name} {m}")));
    if s.is_empty() {
        return bad("is empty".into());
    }
    if s.len() > MAX_METADATA_FIELD_BYTES {
        return bad(format!("is {} bytes, more than {MAX_METADATA_FIELD_BYTES}", s.len()));
    }
    if let Some(c) = s.chars().find(|&c| (c.is_control() && !matches!(c, '\t' | '\n' | '\r')) || c == '\u{fffe}' || c == '\u{ffff}') {
        return bad(format!("holds the character U+{:04X}", c as u32));
    }
    Ok(())
}

fn check_language(l: &str) -> Result<(), Error> {
    let ok = l.len() <= 35 && {
        let mut parts = l.split('-');
        let first = parts.next().unwrap_or("");
        (2..=8).contains(&first.len())
            && first.bytes().all(|c| c.is_ascii_alphabetic())
            && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_alphanumeric()))
    };
    if ok {
        Ok(())
    } else {
        Err(Error::BadMetadata(format!("language {l:?} is not a BCP 47 tag shape such as en or en-GB")))
    }
}

fn xml_escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// A PDF text string: a literal string with escapes if `s` is printable ASCII, else UTF-16BE with a BOM in a
/// hex string.
fn pdf_text_string(s: &str) -> String {
    if s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        let mut out = String::from("(");
        for c in s.chars() {
            if matches!(c, '(' | ')' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(')');
        out
    } else {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let digit = |u: u16, shift: u32| char::from(HEX[usize::from((u >> shift) & 0xF)]);
        // Four digits per UTF-16 unit, and a unit is at most as many as the bytes of the text.
        let mut out = String::with_capacity(6 + 4 * s.len());
        out.push_str("<FEFF");
        for u in s.encode_utf16() {
            out.extend([digit(u, 12), digit(u, 8), digit(u, 4), digit(u, 0)]);
        }
        out.push('>');
        out
    }
}

impl Metadata {
    /// The XMP packet for `self`. `pdfa` adds the PDF/A-4 identification (`pdfaid:part` 4, `pdfaid:rev` 2020) and
    /// `pdfua` the PDF/UA-2 identification (`pdfuaid:part` 2, `pdfuaid:rev` 2024), both in the one description;
    /// without either `self` must not be empty.
    fn xmp(&self, pdfa: bool, pdfua: bool) -> String {
        let mut x = String::from(concat!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n",
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
            "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"",
        ));
        if pdfa {
            x.push_str(" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"");
        }
        if pdfua {
            x.push_str(" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"");
        }
        x.push_str(">\n");
        if pdfa {
            x.push_str("<pdfaid:part>4</pdfaid:part>\n<pdfaid:rev>2020</pdfaid:rev>\n");
        }
        if pdfua {
            x.push_str("<pdfuaid:part>2</pdfuaid:part>\n<pdfuaid:rev>2024</pdfuaid:rev>\n");
        }
        let mut prop = |name: &str, wrap: Option<(&str, &str)>, v: &str| {
            x.push_str(&format!("<{name}>"));
            if let Some((container, li)) = wrap {
                x.push_str(&format!("<rdf:{container}><rdf:li{li}>"));
            }
            xml_escape(v, &mut x);
            if let Some((container, _)) = wrap {
                x.push_str(&format!("</rdf:li></rdf:{container}>"));
            }
            x.push_str(&format!("</{name}>\n"));
        };
        const DEFAULT: &str = " xml:lang=\"x-default\"";
        if let Some(v) = &self.title {
            prop("dc:title", Some(("Alt", DEFAULT)), v);
        }
        if let Some(v) = &self.author {
            prop("dc:creator", Some(("Seq", "")), v);
        }
        if let Some(v) = &self.subject {
            prop("dc:description", Some(("Alt", DEFAULT)), v);
        }
        if let Some(v) = &self.keywords {
            prop("pdf:Keywords", None, v);
        }
        if let Some(v) = &self.creator {
            prop("xmp:CreatorTool", None, v);
        }
        if let Some(v) = &self.producer {
            prop("pdf:Producer", None, v);
        }
        if let Some(v) = &self.language {
            prop("dc:language", Some(("Bag", "")), v);
        }
        if let Some(t) = &self.created {
            prop("xmp:CreateDate", None, &t.to_xmp());
        }
        if let Some(t) = &self.modified {
            prop("xmp:ModifyDate", None, &t.to_xmp());
            prop("xmp:MetadataDate", None, &t.to_xmp());
        }
        x.push_str("</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"r\"?>");
        x
    }
}

/// A built-in face: one of the twelve Latin faces of the PDF core 14 (Symbol and ZapfDingbats are not offered). The
/// discriminants are the face codes of the C ABI, so they never change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Helvetica,
    HelveticaBold,
    Courier,
    CourierBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    CourierOblique,
    CourierBoldOblique,
    TimesRoman,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
}

/// The family of a built-in face, for [`Font::of_family`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Sans,
    Mono,
    Serif,
}

/// The name a built-in face has in a page's font resources: `F1` to `F4` for the four faces every file (outside
/// PDF/A and PDF/UA mode) holds, `FS` and the face code (`FS4` to `FS11`) for the eight others, which are written
/// only when text uses them. Added fonts are `F5` and up, so no two names meet.
pub(crate) struct FontRes(Font);

impl fmt::Display for FontRes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.index() {
            i @ 0..=3 => write!(f, "F{}", i + 1),
            i => write!(f, "FS{i}"),
        }
    }
}

impl Font {
    pub const ALL: [Font; 12] = [
        Font::Helvetica,
        Font::HelveticaBold,
        Font::Courier,
        Font::CourierBold,
        Font::HelveticaOblique,
        Font::HelveticaBoldOblique,
        Font::CourierOblique,
        Font::CourierBoldOblique,
        Font::TimesRoman,
        Font::TimesBold,
        Font::TimesItalic,
        Font::TimesBoldItalic,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// The resource name of this face in a page's `/Font` dictionary.
    pub(crate) fn res(self) -> FontRes {
        FontRes(self)
    }

    /// The face of `family` with the given weight and slant.
    pub(crate) fn of_family(family: Family, bold: bool, italic: bool) -> Font {
        match (family, bold, italic) {
            (Family::Sans, false, false) => Font::Helvetica,
            (Family::Sans, true, false) => Font::HelveticaBold,
            (Family::Sans, false, true) => Font::HelveticaOblique,
            (Family::Sans, true, true) => Font::HelveticaBoldOblique,
            (Family::Mono, false, false) => Font::Courier,
            (Family::Mono, true, false) => Font::CourierBold,
            (Family::Mono, false, true) => Font::CourierOblique,
            (Family::Mono, true, true) => Font::CourierBoldOblique,
            (Family::Serif, false, false) => Font::TimesRoman,
            (Family::Serif, true, false) => Font::TimesBold,
            (Family::Serif, false, true) => Font::TimesItalic,
            (Family::Serif, true, true) => Font::TimesBoldItalic,
        }
    }

    pub fn base_name(self) -> &'static str {
        match self {
            Font::Helvetica => "Helvetica",
            Font::HelveticaBold => "Helvetica-Bold",
            Font::Courier => "Courier",
            Font::CourierBold => "Courier-Bold",
            Font::HelveticaOblique => "Helvetica-Oblique",
            Font::HelveticaBoldOblique => "Helvetica-BoldOblique",
            Font::CourierOblique => "Courier-Oblique",
            Font::CourierBoldOblique => "Courier-BoldOblique",
            Font::TimesRoman => "Times-Roman",
            Font::TimesBold => "Times-Bold",
            Font::TimesItalic => "Times-Italic",
            Font::TimesBoldItalic => "Times-BoldItalic",
        }
    }

    fn metrics(self) -> &'static Metrics {
        match self {
            Font::Helvetica => &fontdata::HELVETICA,
            Font::HelveticaBold => &fontdata::HELVETICA_BOLD,
            Font::Courier => &fontdata::COURIER,
            Font::CourierBold => &fontdata::COURIER_BOLD,
            Font::HelveticaOblique => &fontdata::HELVETICA_OBLIQUE,
            Font::HelveticaBoldOblique => &fontdata::HELVETICA_BOLD_OBLIQUE,
            Font::CourierOblique => &fontdata::COURIER_OBLIQUE,
            Font::CourierBoldOblique => &fontdata::COURIER_BOLD_OBLIQUE,
            Font::TimesRoman => &fontdata::TIMES_ROMAN,
            Font::TimesBold => &fontdata::TIMES_BOLD,
            Font::TimesItalic => &fontdata::TIMES_ITALIC,
            Font::TimesBoldItalic => &fontdata::TIMES_BOLD_ITALIC,
        }
    }

    /// Advance width in 1/1000 em of the WinAnsi code that `c` is written as.
    fn char_width(self, c: char) -> u32 {
        self.metrics().widths[winansi_code(c) as usize] as u32
    }

    pub fn text_width(self, s: &str, size: f32) -> f32 {
        s.chars().map(|c| self.char_width(c) as u64).sum::<u64>() as f32 * size / 1000.0
    }
}

/// WinAnsi byte for `c`: printable ASCII and Latin-1 pass through, anything
/// else is written (and measured) as `?`.
fn winansi_code(c: char) -> u8 {
    match c as u32 {
        32..=126 | 160..=255 => c as u32 as u8,
        _ => b'?',
    }
}

/// Pixel data for an image.
#[derive(Debug, Clone)]
pub struct Image {
    width: u32,
    height: u32,
    data: ImageData,
    /// One byte per pixel, drawn as a soft mask. `None` when the image is opaque.
    alpha: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
enum ImageData {
    Rgb(Vec<u8>),
    Gray(Vec<u8>),
    Jpeg { bytes: Vec<u8>, components: u8 },
}

impl Image {
    /// 8-bit RGB, row-major, `width * height * 3` bytes.
    pub fn rgb(width: u32, height: u32, data: Vec<u8>) -> Result<Image, Error> {
        check_len(width, height, 3, data.len())?;
        Ok(Image { width, height, data: ImageData::Rgb(data), alpha: None })
    }

    /// 8-bit grayscale, row-major, `width * height` bytes.
    pub fn gray(width: u32, height: u32, data: Vec<u8>) -> Result<Image, Error> {
        check_len(width, height, 1, data.len())?;
        Ok(Image { width, height, data: ImageData::Gray(data), alpha: None })
    }

    /// 8-bit baseline/progressive JPEG, embedded unchanged. Gray and RGB only.
    pub fn jpeg(bytes: Vec<u8>) -> Result<Image, Error> {
        let (width, height, components) = parse_jpeg(&bytes)?;
        if components != 1 && components != 3 {
            return Err(Error::BadJpeg(format!("{components} components unsupported")));
        }
        Ok(Image { width, height, data: ImageData::Jpeg { bytes, components }, alpha: None })
    }

    /// A PNG of any colour type and bit depth, Adam7 interlacing included, decoded to 8-bit gray or RGB. An alpha
    /// channel or a `tRNS` chunk becomes a soft mask; an image that turns out opaque has none. Gamma, colour profile
    /// and animation chunks are ignored.
    pub fn png(bytes: &[u8]) -> Result<Image, Error> {
        Image::png_within(bytes, u64::MAX)
    }

    /// As [`Image::png`], but refuses a PNG whose decoded pixels and soft mask would take more than `budget` bytes,
    /// before it is inflated.
    pub(crate) fn png_within(bytes: &[u8], budget: u64) -> Result<Image, Error> {
        let d = png::decode(bytes, budget)?;
        let data = if d.gray { ImageData::Gray(d.pixels) } else { ImageData::Rgb(d.pixels) };
        Ok(Image { width: d.width, height: d.height, data, alpha: d.alpha })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes of pixel or JPEG data plus soft mask: what the image counts toward the content limit.
    pub(crate) fn data_len(&self) -> usize {
        self.alpha.as_ref().map_or(0, Vec::len)
            + match &self.data {
                ImageData::Rgb(d) | ImageData::Gray(d) => d.len(),
                ImageData::Jpeg { bytes, .. } => bytes.len(),
            }
    }
}

fn check_len(w: u32, h: u32, ch: usize, len: usize) -> Result<(), Error> {
    let want = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(ch))
        .ok_or_else(|| Error::BadImageData("dimensions overflow".into()))?;
    if w == 0 || h == 0 {
        return Err(Error::BadImageData("zero dimension".into()));
    }
    if want != len {
        return Err(Error::BadImageData(format!("expected {want} bytes, got {len}")));
    }
    Ok(())
}

/// Largest frame a JPEG header may declare. The stream is embedded unchanged, so the declared size is what a
/// viewer allocates for; a 16-bit header alone can claim 65535 x 65535.
const MAX_JPEG_PIXELS: u64 = 100_000_000;

fn parse_jpeg(b: &[u8]) -> Result<(u32, u32, u8), Error> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return Err(Error::BadJpeg("missing SOI marker".into()));
    }
    let mut i = 2;
    let mut frame = None;
    let mut sos = false;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return Err(Error::BadJpeg("expected marker".into()));
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        // EOI before SOS: nothing after it is image data, so a frame header past it would be a decoy.
        if m == 0xD9 {
            break;
        }
        if m == 0xD8 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        // The length counts its own two bytes. A smaller value would make the scan below re-read the segment's
        // own bytes as markers, which a real decoder does not.
        if len < 2 {
            return Err(Error::BadJpeg("segment length below 2".into()));
        }
        if i + 2 + len > b.len() {
            return Err(Error::BadJpeg("truncated segment".into()));
        }
        // SOF0-SOF15 minus DHT (C4), JPG (C8) and DAC (CC). A decoder uses one frame header, so a second one,
        // or one for a coding process this code does not describe, would let a decoy frame pass the checks below.
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            if frame.is_some() {
                return Err(Error::BadJpeg("more than one frame header".into()));
            }
            if m > 0xC2 {
                return Err(Error::BadJpeg(format!(
                    "SOF marker 0x{m:02X} unsupported, only baseline and progressive Huffman (SOF0-SOF2)"
                )));
            }
            if len < 8 {
                return Err(Error::BadJpeg("truncated SOF".into()));
            }
            let p = b[i + 4];
            if p != 8 {
                return Err(Error::BadJpeg(format!("{p}-bit samples unsupported, only 8-bit")));
            }
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            let n = b[i + 9];
            if len != 8 + 3 * n as usize {
                return Err(Error::BadJpeg(format!("SOF length {len} does not match {n} components")));
            }
            if w == 0 || h == 0 {
                return Err(Error::BadJpeg("zero dimension".into()));
            }
            if w as u64 * h as u64 > MAX_JPEG_PIXELS {
                return Err(Error::BadJpeg(format!(
                    "{w}x{h} exceeds the {MAX_JPEG_PIXELS} pixel limit"
                )));
            }
            frame = Some((w, h, n));
        } else if m == 0xDA {
            sos = true;
            break;
        }
        i += 2 + len;
    }
    let frame = frame.ok_or_else(|| Error::BadJpeg("no SOF0-SOF2 marker found".into()))?;
    if !sos {
        return Err(Error::BadJpeg("no SOS marker before end of image".into()));
    }
    Ok(frame)
}

#[derive(Debug, Clone)]
pub struct Table {
    /// Column widths in points. Cells beyond this many columns are an error.
    pub column_widths: Vec<f32>,
    pub header: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
    pub font_size: f32,
}

#[derive(Debug, Clone)]
pub enum Block {
    Text { text: String, font: Font, size: f32 },
    /// Text in a font added with [`Document::add_font`].
    FontText { text: String, font: FontId, size: f32 },
    Table(Table),
    /// A table set in the added font `font`, for the header and the body. See [`Document::add_table_with_font`].
    FontTable { table: Table, font: FontId },
    /// `width` in points; height follows the aspect ratio.
    Image { image: Image, width: f32 },
    /// An SVG drawn as vector graphics. `width` in points; the height follows the aspect ratio, as for an image.
    Svg { svg: Svg, width: f32 },
    PageBreak,
    /// Names the place of the next content (the top of its first line, row, image or svg) for [`Link::Anchor`].
    /// Add it before the block it names. See [`Document::add_anchor`].
    Anchor { name: String },
    /// A bookmark for the place of the next content, nested by `level` (1 to 8). See [`Document::add_bookmark`].
    Bookmark { title: String, level: u8 },
    /// A form field, placed like an image (at the left margin, on a new page if it does not fit, 8 pt below it).
    /// See [`Document::add_field`].
    Field(Field),
}

/// Most bytes of a [`Link::Uri`].
pub const MAX_URI_BYTES: usize = 2048;
/// Most bytes of an anchor name.
pub const MAX_ANCHOR_NAME_BYTES: usize = 64;
/// Most bytes of a bookmark title.
pub const MAX_BOOKMARK_TITLE_BYTES: usize = 1024;
/// Deepest bookmark level; the first level is 1.
pub const MAX_BOOKMARK_LEVEL: u8 = 8;

/// The target of a link made with [`Document::link_last`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Link {
    /// An external address: 1 to [`MAX_URI_BYTES`] bytes of printable ASCII (percent-encode a space or a
    /// non-ASCII character) with the scheme `http`, `https` or `mailto` and something after the `:`.
    Uri(String),
    /// An anchor of this document by name, added with [`Document::add_anchor`] before or after the link.
    Anchor(String),
}

impl Link {
    fn check(&self) -> Result<(), Error> {
        match self {
            Link::Uri(u) => check_uri(u),
            Link::Anchor(n) => check_anchor_name(n),
        }
    }
}

fn check_uri(u: &str) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadLink(format!("uri {m}")));
    if u.is_empty() || u.len() > MAX_URI_BYTES {
        return bad(format!("is {} bytes, not 1 to {MAX_URI_BYTES}", u.len()));
    }
    if let Some(b) = u.bytes().find(|b| !(0x21..=0x7e).contains(b)) {
        return bad(format!("holds the byte 0x{b:02X}; use printable ASCII and percent-encode the rest"));
    }
    let Some((scheme, rest)) = u.split_once(':') else { return bad("has no scheme".into()) };
    if !["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
        return bad(format!("scheme {scheme:?} is not http, https or mailto"));
    }
    if rest.is_empty() {
        return bad("has nothing after the scheme".into());
    }
    Ok(())
}

fn check_anchor_name(n: &str) -> Result<(), Error> {
    if n.is_empty() || n.len() > MAX_ANCHOR_NAME_BYTES || !n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
        return Err(Error::BadLink(format!("anchor name {n:?} is not 1 to {MAX_ANCHOR_NAME_BYTES} bytes of A-Z a-z 0-9 . _ -")));
    }
    Ok(())
}

fn check_bookmark_title(n: usize, t: &str) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadBookmark(format!("bookmark {n}: title {m}")));
    if t.is_empty() {
        return bad("is empty".into());
    }
    if t.len() > MAX_BOOKMARK_TITLE_BYTES {
        return bad(format!("is {} bytes, more than {MAX_BOOKMARK_TITLE_BYTES}", t.len()));
    }
    if let Some(c) = t.chars().find(|&c| (c.is_control() && !matches!(c, '\t' | '\n' | '\r')) || c == '\u{fffe}' || c == '\u{ffff}') {
        return bad(format!("holds the character U+{:04X}", c as u32));
    }
    Ok(())
}

/// Handle to a font added with [`Document::add_font`]. It is valid for the document that added the font and
/// for clones that still hold that font. Any other document rejects it at `render` with [`Error::BadFont`],
/// including a clone that has since added a different font at the same position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontId {
    uid: u64,
    index: u32,
}

/// A built-in face or an added font, for [`Document::add_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontRef {
    Standard(Font),
    Custom(FontId),
}

impl fmt::Display for Timestamp {
    /// The XMP form, `2026-11-29T14:45:26+08:00` (`Z` for a zero offset).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_xmp())
    }
}

impl From<Font> for FontRef {
    fn from(f: Font) -> FontRef {
        FontRef::Standard(f)
    }
}

impl From<FontId> for FontRef {
    fn from(f: FontId) -> FontRef {
        FontRef::Custom(f)
    }
}

/// Most UTF-8 bytes of one slot of a [`Band`].
pub const MAX_HEADER_FOOTER_SLOT_BYTES: usize = 1024;
/// Highest `first_page_number` of a [`HeaderFooter`].
pub const MAX_FIRST_PAGE_NUMBER: u32 = 1_000_000;
/// Smallest and largest font size of a [`Band`].
const BAND_SIZE_RANGE: std::ops::RangeInclusive<f32> = 1.0..=20.0;
/// Distance of a header baseline from the top edge and of a footer baseline from the bottom edge.
const BAND_OFFSET: f32 = 30.0;

/// One band of a [`HeaderFooter`]: up to three one-line texts in one font and size.
///
/// A slot may hold the placeholders `{page}` (the page number: `first_page_number` plus the zero-based page
/// index), `{pages}` (the number of the last page: `first_page_number` plus the page count minus 1), `{{` and
/// `}}` (a literal `{` and `}`). Any other `{` or `}` is rejected by [`Document::set_header_footer`]. A slot is
/// not empty (use `None`), at most [`MAX_HEADER_FOOTER_SLOT_BYTES`] bytes of UTF-8, and holds no control
/// character (C0, DEL, C1) except TAB, which is drawn as a space. `size` is 1 to 20 points.
///
/// `Band` is `non_exhaustive`: build one from `Band::default()` (no text, Helvetica, 9 pt) and assign fields.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Band {
    /// Text at the left margin (x = `margin_left`).
    pub left: Option<String>,
    /// Text centred in the text area (the page between the left and right margins).
    pub center: Option<String>,
    /// Text ending at the right margin (x = `width - margin_right`).
    pub right: Option<String>,
    /// The font of all three slots: a built-in face or a font added to the same document.
    pub font: FontRef,
    /// The font size in points, 1 to 20.
    pub size: f32,
}

impl Default for Band {
    fn default() -> Band {
        Band { left: None, center: None, right: None, font: FontRef::Standard(Font::Helvetica), size: 9.0 }
    }
}

impl Band {
    fn slots(&self) -> [&Option<String>; 3] {
        [&self.left, &self.center, &self.right]
    }

    fn has_text(&self) -> bool {
        self.slots().iter().any(|s| s.is_some())
    }
}

/// Headers, footers and page numbering of one [`Document`], set with [`Document::set_header_footer`].
///
/// The header baseline is 30 pt below the top edge and the footer baseline 30 pt above the bottom edge, inside
/// the margin, so the body never moves. A document whose bands have no text renders exactly as without this
/// feature. `render` fails with [`Error::BadDimension`] if the slots of a band overlap on any page or one slot
/// is wider than the text width (495 pt on the default page).
///
/// `HeaderFooter` is `non_exhaustive`: build one from `HeaderFooter::default()` and assign the fields.
///
/// ```
/// # use pdfgen_core::{Document, HeaderFooter};
/// let mut hf = HeaderFooter::default();
/// hf.header.left = Some("Quarterly report".into());
/// hf.footer.center = Some("Page {page} of {pages}".into());
/// let mut doc = Document::new();
/// doc.set_header_footer(hf).unwrap();
/// assert!(doc.render().unwrap().starts_with(b"%PDF-"));
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HeaderFooter {
    /// The band at the top of every page.
    pub header: Band,
    /// The band at the bottom of every page.
    pub footer: Band,
    /// The number `{page}` shows on the first page, at most [`MAX_FIRST_PAGE_NUMBER`]. Default 1.
    pub first_page_number: u32,
    /// Leave the first page without header and footer (its number still counts).
    pub skip_first_page: bool,
}

impl Default for HeaderFooter {
    fn default() -> HeaderFooter {
        HeaderFooter { header: Band::default(), footer: Band::default(), first_page_number: 1, skip_first_page: false }
    }
}

/// A parsed slot text.
enum Part {
    Lit(String),
    Page,
    Pages,
}

/// Splits a slot into literals and placeholders. TAB becomes a space. Fails with a message on a stray brace.
fn parse_template(s: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\t' => lit.push(' '),
            '{' if it.peek() == Some(&'{') => {
                it.next();
                lit.push('{');
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
                lit.push('}');
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match it.next() {
                        Some('}') => break,
                        Some(n) if n != '{' => name.push(n),
                        _ => return Err(format!("{s:?} has a '{{' that is not {{page}}, {{pages}} or {{{{")),
                    }
                }
                let part = match name.as_str() {
                    "page" => Part::Page,
                    "pages" => Part::Pages,
                    _ => return Err(format!("{s:?} has the unknown placeholder {{{name}}}")),
                };
                if !lit.is_empty() {
                    parts.push(Part::Lit(std::mem::take(&mut lit)));
                }
                parts.push(part);
            }
            '}' => return Err(format!("{s:?} has a '}}' that is not {{{{ or }}}}")),
            c => lit.push(c),
        }
    }
    if !lit.is_empty() {
        parts.push(Part::Lit(lit));
    }
    Ok(parts)
}

fn expand_template(parts: &[Part], page: u64, pages: u64) -> String {
    let mut s = String::new();
    for p in parts {
        match p {
            Part::Lit(l) => s.push_str(l),
            Part::Page => s.push_str(&page.to_string()),
            Part::Pages => s.push_str(&pages.to_string()),
        }
    }
    s
}

impl HeaderFooter {
    fn check(&self, doc: &Document) -> Result<(), Error> {
        let bad = |m: String| Err(Error::BadHeaderFooter(m));
        if self.first_page_number > MAX_FIRST_PAGE_NUMBER {
            return bad(format!("first_page_number {} is more than {MAX_FIRST_PAGE_NUMBER}", self.first_page_number));
        }
        for (name, band) in [("header", &self.header), ("footer", &self.footer)] {
            if !BAND_SIZE_RANGE.contains(&band.size) {
                return bad(format!("{name} size must be between 1 and 20, got {}", band.size));
            }
            if let FontRef::Custom(id) = band.font {
                if doc.font_index(id).is_err() {
                    return bad(format!("{name} font does not belong to this document"));
                }
            }
            for (slot, text) in ["left", "center", "right"].into_iter().zip(band.slots()) {
                let Some(s) = text else { continue };
                if s.is_empty() {
                    return bad(format!("{name} {slot} text is empty (use None)"));
                }
                if s.len() > MAX_HEADER_FOOTER_SLOT_BYTES {
                    return bad(format!("{name} {slot} text is {} bytes, more than {MAX_HEADER_FOOTER_SLOT_BYTES}", s.len()));
                }
                if let Some(c) = s.chars().find(|&c| c.is_control() && c != '\t') {
                    return bad(format!("{name} {slot} text holds the character U+{:04X}", c as u32));
                }
                if let Err(m) = parse_template(s) {
                    return bad(format!("{name} {slot} text {m}"));
                }
            }
        }
        Ok(())
    }
}

/// A validated TrueType font file kept for embedding.
#[derive(Clone)]
struct CustomFont {
    /// Unique to this font across all documents; clones share it, so a `FontId` stays valid in a clone.
    uid: u64,
    data: Vec<u8>,
    info: truetype::FontInfo,
}

impl fmt::Debug for CustomFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CustomFont({} bytes, {})", self.data.len(), self.info.ps_name)
    }
}

/// Source of `CustomFont::uid`.
static NEXT_FONT_UID: AtomicU64 = AtomicU64::new(1);

/// A PDF/A conformance level, for [`Document::set_pdfa`].
///
/// `PdfaLevel` is `non_exhaustive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PdfaLevel {
    /// PDF/A-4 (ISO 19005-4:2020), base level: the part defined on PDF 2.0.
    A4,
}

/// A PDF/UA conformance level, for [`Document::set_pdfua`].
///
/// `PdfuaLevel` is `non_exhaustive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PdfuaLevel {
    /// PDF/UA-2 (ISO 14289-2:2024): the part defined on PDF 2.0.
    Ua2,
}

/// How the lines of a text block sit between the margins, for [`TextStyle::align`].
///
/// `Justify` widens the spaces of every line of a paragraph but its last, and of no line that ends at a line break
/// (`\n`): a line with no space, and a paragraph whose only line is its last, stay at the left margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// A colour as `0xRRGGBB` (bits above the 24th must be 0).
pub type Rgb = u32;

/// The look of one text block, set with [`Document::style_last`]. `TextStyle::default()` is the rendering of a block
/// that was never styled.
///
/// A line's width is its glyph advances plus `letter_spacing` after every character, the last one included (what a
/// PDF viewer advances by). `Center` and `Right` place a line by that width; `underline` and `strike` are as long as it
/// (the full text width for a justified line).
///
/// ```
/// # use pdfgen_core::{Align, Document, Font, TextStyle};
/// let mut doc = Document::new();
/// doc.add_text("Title", Font::TimesBold, 24.0);
/// doc.style_last(TextStyle { align: Align::Center, color: 0x1F4E79, underline: true, ..TextStyle::default() }).unwrap();
/// assert!(doc.render().unwrap().starts_with(b"%PDF-"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub align: Align,
    /// Text and decoration colour, `0xRRGGBB`; the default `0` is black.
    pub color: Rgb,
    /// A rule under the text: `0.05 * size` thick (at least 0.5 pt), `0.12 * size` below the baseline.
    pub underline: bool,
    /// A rule through the text, `0.28 * size` above the baseline, as thick as an underline.
    pub strike: bool,
    /// Points added after each character: finite, from [`TextStyle::MIN_LETTER_SPACING`] to
    /// [`TextStyle::MAX_LETTER_SPACING`]. Default 0.
    pub letter_spacing: f32,
    /// Line height as a factor of the font size: `0` is the default (1.2), otherwise finite, from
    /// [`TextStyle::MIN_LINE_HEIGHT`] to [`TextStyle::MAX_LINE_HEIGHT`], and a line must fit the text area of the page.
    pub line_height: f32,
}

impl Default for TextStyle {
    fn default() -> TextStyle {
        TextStyle { align: Align::Left, color: 0, underline: false, strike: false, letter_spacing: 0.0, line_height: 0.0 }
    }
}

impl TextStyle {
    pub const MIN_LETTER_SPACING: f32 = -2.0;
    pub const MAX_LETTER_SPACING: f32 = 50.0;
    pub const MIN_LINE_HEIGHT: f32 = 0.8;
    pub const MAX_LINE_HEIGHT: f32 = 3.0;

    /// Fails with [`Error::BadDimension`], naming the value, unless every field is in range.
    fn check(&self) -> Result<(), Error> {
        if self.color >> 24 != 0 {
            return Err(Error::BadDimension(format!("text color must be 0xRRGGBB (24 bits), got {:#x}", self.color)));
        }
        let ls = self.letter_spacing;
        if !(ls.is_finite() && (Self::MIN_LETTER_SPACING..=Self::MAX_LETTER_SPACING).contains(&ls)) {
            return Err(Error::BadDimension(format!(
                "letter spacing must be between {} and {} pt, got {ls}",
                Self::MIN_LETTER_SPACING,
                Self::MAX_LETTER_SPACING
            )));
        }
        let lh = self.line_height;
        if !(lh == 0.0 || (lh.is_finite() && (Self::MIN_LINE_HEIGHT..=Self::MAX_LINE_HEIGHT).contains(&lh))) {
            return Err(Error::BadDimension(format!(
                "line height must be 0 (the default) or between {} and {} times the font size, got {lh}",
                Self::MIN_LINE_HEIGHT,
                Self::MAX_LINE_HEIGHT
            )));
        }
        Ok(())
    }

    /// The line height factor in force: the default 1.2 for 0.
    fn leading(&self) -> f32 {
        if self.line_height == 0.0 {
            LEADING
        } else {
            self.line_height
        }
    }
}

/// Most bytes of the alternative text of [`Document::alt_last`].
pub const MAX_ALT_BYTES: usize = 1024;

/// What a block is in the structure tree, set with [`Document::heading_last`], [`Document::alt_last`] or
/// [`Document::artifact_last`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Role {
    Heading(u8),
    Alt(String),
    Artifact,
}

impl Role {
    fn describe(&self) -> String {
        match self {
            Role::Heading(l) => format!("heading {l}"),
            Role::Alt(_) => "alternative text".to_string(),
            Role::Artifact => "decorative".to_string(),
        }
    }
}

fn check_alt(t: &str) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadPdfUa(format!("alt_last: alternative text {m}")));
    if t.is_empty() || t.len() > MAX_ALT_BYTES {
        return bad(format!("is {} bytes, not 1 to {MAX_ALT_BYTES}", t.len()));
    }
    if t.trim().is_empty() {
        return bad("is blank".into());
    }
    if let Some(c) = t.chars().find(|&c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) {
        return bad(format!("holds the character U+{:04X}", c as u32));
    }
    Ok(())
}

/// The marked-content tag of each heading level.
const HEADING_TAGS: [&str; 6] = ["H1", "H2", "H3", "H4", "H5", "H6"];

/// The `/Contents` string of the annotation of a linked block in PDF/UA mode: the first 256 bytes of its text with
/// whitespace collapsed (cut on a character boundary), or its alternative text, as a PDF text string.
fn ua_link_contents(b: &Block, role: Option<&Role>) -> String {
    let s = match (b, role) {
        (Block::Text { text, .. } | Block::FontText { text, .. }, _) => {
            let mut s = String::new();
            for w in text.split_whitespace() {
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(w);
                if s.len() >= 256 {
                    break;
                }
            }
            let mut n = s.len().min(256);
            while !s.is_char_boundary(n) {
                n -= 1;
            }
            s.truncate(n);
            s
        }
        (_, Some(Role::Alt(a))) => a.clone(),
        _ => String::new(),
    };
    pdf_text_string(&s)
}

/// Options of [`Document::add_html`].
///
/// `HtmlOptions` is `non_exhaustive`: build one from `HtmlOptions::default()` and assign the fields to change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HtmlOptions {
    /// Add a bookmark for each heading (`h1` to `h6`), at the level of the heading. A level that skips (an `h3`
    /// straight after an `h1`) is raised to the level of the bookmark before it plus one. Default `false`.
    pub bookmarks: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Document {
    blocks: Vec<Block>,
    /// Bytes of image data in `blocks`: what the images already added take of `max_content_bytes`.
    image_held: usize,
    /// Elements and path segments of the SVGs in `blocks`, against the document-wide SVG limits.
    svg_held: svg::SvgHeld,
    fonts: Vec<CustomFont>,
    limits: Limits,
    page: PageSetup,
    metadata: Metadata,
    header_footer: HeaderFooter,
    /// `(block index, link)`, ascending by index.
    links: Vec<(usize, Link)>,
    pdfa: Option<PdfaLevel>,
    /// `(block index, role)`, ascending by index, at most one per block.
    roles: Vec<(usize, Role)>,
    pdfua: Option<PdfuaLevel>,
    /// `(block index, kind, contents)`, ascending by index, at most one of each kind per block.
    annots: Vec<(usize, AnnotKind, String)>,
    /// `(normalised name, font)` of [`Document::name_font`], for the CSS `font-family` of [`Document::add_html`].
    font_names: Vec<(String, FontId)>,
    /// `(block index, style)` of [`Document::style_last`], ascending by index, at most one per block.
    styles: Vec<(usize, TextStyle)>,
    /// Set by [`Document::set_encryption`]; `render` encrypts the file with it.
    encryption: Option<Encryption>,
}

impl Document {
    pub fn new() -> Document {
        Document::default()
    }

    pub fn add(&mut self, block: Block) -> &mut Self {
        match &block {
            Block::Image { image, .. } => self.image_held += image.data_len(),
            Block::Svg { svg, .. } => self.svg_held.add(svg),
            _ => {}
        }
        self.blocks.push(block);
        self
    }

    /// Adds text in a built-in [`Font`] or in a [`FontId`] returned by [`Document::add_font`].
    pub fn add_text(&mut self, text: &str, font: impl Into<FontRef>, size: f32) -> &mut Self {
        match font.into() {
            FontRef::Standard(font) => self.add(Block::Text { text: text.to_string(), font, size }),
            FontRef::Custom(font) => self.add(Block::FontText { text: text.to_string(), font, size }),
        }
    }

    /// Checks that a font file of `len` bytes may be added: the document must hold fewer than `max_fonts`
    /// fonts, `len` must not pass `max_font_file_bytes`, and the font files together must stay within
    /// `max_content_bytes`. [`Document::add_font`] applies it first; a caller holding the bytes elsewhere can
    /// call it before copying them. Fails with [`Error::BadFont`].
    pub fn check_font_len(&self, len: usize) -> Result<(), Error> {
        if self.fonts.len() >= self.limits.max_fonts {
            return Err(Error::BadFont(format!("a document holds at most {} fonts", self.limits.max_fonts)));
        }
        if len > self.limits.max_font_file_bytes {
            return Err(Error::BadFont(format!(
                "font file is {} bytes, over the {} byte limit",
                len, self.limits.max_font_file_bytes
            )));
        }
        let held: usize = self.fonts.iter().map(|f| f.data.len()).sum();
        if held.saturating_add(len) > self.limits.max_content_bytes {
            return Err(Error::BadFont(format!("font files together exceed {} bytes", self.limits.max_content_bytes)));
        }
        Ok(())
    }

    /// Adds a TrueType font (a single `glyf`-outline font; not CFF, a collection or a variable font) and
    /// returns a handle for [`Document::add_text`]. Only the glyphs the document uses are embedded, and a font
    /// that no text uses is not written. Characters the font has no glyph for are drawn as its glyph 0.
    ///
    /// Fails with [`Error::BadFont`] if the file is not a usable font, forbids embedding (`OS/2` fsType
    /// "restricted licence"), or breaks a limit of this document (see [`Document::check_font_len`] and
    /// [`Limits`]): more than `max_font_file_bytes` for the file, `max_fonts` fonts, or `max_content_bytes` for
    /// all font files together. The defaults are 16 MiB, 64 fonts and 256 MiB. The caller is responsible for
    /// the font's licence.
    pub fn add_font(&mut self, ttf: Vec<u8>) -> Result<FontId, Error> {
        self.check_font_len(ttf.len())?;
        let info = truetype::parse(&ttf)?;
        let index = self.fonts.len() as u32;
        let uid = NEXT_FONT_UID.fetch_add(1, Ordering::Relaxed);
        self.fonts.push(CustomFont { uid, data: ttf, info });
        Ok(FontId { uid, index })
    }

    /// The limits `render` and `add_font` apply to this document; [`Limits::CEILING`] unless changed.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Sets the limits of this document. Call it before `add_font`, `add_html` and `add_png`: the font limits and the
    /// content-bytes limit apply when a font is added and when `add_html` or `add_png` adds a PNG; pages, columns
    /// and content bytes apply at `render`. A clone keeps the limits.
    ///
    /// Fails with [`Error::BadLimit`], leaving the old limits, if a field is below its floor or above its
    /// ceiling (see [`Limits`]), or if the fonts the document already holds are more than `max_fonts`, include
    /// a file larger than `max_font_file_bytes`, or together pass `max_content_bytes`.
    pub fn set_limits(&mut self, limits: Limits) -> Result<(), Error> {
        limits.check()?;
        if self.fonts.len() > limits.max_fonts {
            return Err(Error::BadLimit(format!(
                "the document holds {} fonts, more than max_fonts {}",
                self.fonts.len(),
                limits.max_fonts
            )));
        }
        if let Some(f) = self.fonts.iter().find(|f| f.data.len() > limits.max_font_file_bytes) {
            return Err(Error::BadLimit(format!(
                "the document holds a {} byte font file, over max_font_file_bytes {}",
                f.data.len(),
                limits.max_font_file_bytes
            )));
        }
        let held: usize = self.fonts.iter().map(|f| f.data.len()).sum();
        if held > limits.max_content_bytes {
            return Err(Error::BadLimit(format!(
                "the document's font files are {held} bytes together, over max_content_bytes {}",
                limits.max_content_bytes
            )));
        }
        self.limits = limits;
        Ok(())
    }

    /// The page size and margins `render` uses; A4 with 50 pt margins unless changed with [`Document::set_page`].
    pub fn page(&self) -> PageSetup {
        self.page
    }

    /// Sets the page size and margins of the whole document (see [`PageSetup`]); every page has them. Call it
    /// before [`Document::add_html`]: the HTML adapter sizes tables, rules and pictures to the text width of the
    /// page when the HTML is added. Blocks added earlier by hand are laid out inside the new text area at `render`.
    /// A note icon (see [`Document::annotate_last`]) is drawn in the left margin; a margin under 25 pt puts it
    /// over the start of the text. A header or footer baseline is 30 pt from the page edge whatever the margin.
    ///
    /// Fails with [`Error::BadDimension`], leaving the old page, if a side is outside
    /// [`PageSetup::MIN_SIDE`] to [`PageSetup::MAX_SIDE`], a margin is negative or not finite, or the text area is
    /// under [`PageSetup::MIN_TEXT_AREA`] points wide or tall.
    pub fn set_page(&mut self, page: PageSetup) -> Result<(), Error> {
        page.check()?;
        self.page = page;
        Ok(())
    }

    /// The metadata `render` writes; all `None` unless changed with [`Document::set_metadata`].
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Replaces the metadata of this document. Every field is checked first (see [`Metadata`]).
    ///
    /// Fails with [`Error::BadMetadata`], leaving the old metadata, if a text field or the language is
    /// invalid. Setting `Metadata::default()` removes all metadata.
    pub fn set_metadata(&mut self, metadata: Metadata) -> Result<(), Error> {
        metadata.check()?;
        self.metadata = metadata;
        Ok(())
    }

    /// The headers and footers `render` draws; no text unless changed with [`Document::set_header_footer`].
    pub fn header_footer(&self) -> &HeaderFooter {
        &self.header_footer
    }

    /// Replaces the headers, footers and page numbering of this document. Everything is checked first (see
    /// [`HeaderFooter`]), including that an added font belongs to this document.
    ///
    /// Fails with [`Error::BadHeaderFooter`], leaving the old value, if anything is invalid. Setting
    /// `HeaderFooter::default()` removes them. `render` can still fail with [`Error::BadDimension`] if slots
    /// overlap or are too wide, or with [`Error::TooLarge`].
    pub fn set_header_footer(&mut self, hf: HeaderFooter) -> Result<(), Error> {
        hf.check(self)?;
        self.header_footer = hf;
        Ok(())
    }

    pub fn add_table(&mut self, table: Table) -> &mut Self {
        self.add(Block::Table(table))
    }

    /// Adds a table set in the added font `font`, for the header and the body. Widths come from the font's
    /// advances and cells wrap as text does. An added font is one face, so the header is not bold: the grey
    /// shading of its cells marks it, as for [`Document::add_table`]. A [`FontId`] from another document fails
    /// `render` with [`Error::BadFont`].
    pub fn add_table_with_font(&mut self, table: Table, font: FontId) -> &mut Self {
        self.add(Block::FontTable { table, font })
    }

    /// The PDF/A level `render` conforms to; `None` (the default) writes an ordinary PDF 2.0 file.
    pub fn pdfa(&self) -> Option<PdfaLevel> {
        self.pdfa
    }

    /// Makes `render` write a PDF/A-4 file (`Some`), or an ordinary PDF 2.0 file (`None`, the default). A
    /// PDF/A document needs an added font for all text, since the built-in faces are not embedded: `render`
    /// fails with [`Error::BadPdfa`] for a text block, table, header or footer in a built-in face, an SVG
    /// with text, or a character the added font has no glyph for (including each digit of a `{page}` the font
    /// cannot draw), rather than write a file that claims PDF/A and is not. `render` then also writes an XMP
    /// stream with the PDF/A identification (even with no [`Metadata`]), no `/Info` dictionary (the dates are
    /// in the XMP), an sRGB output intent, and the Print flag on link annotations; the four built-in fonts
    /// are not written at all. A clone keeps the level. Set [`Metadata::language`] as well: PDF/A-4
    /// recommends the catalog `/Lang`. Annotations added with [`Document::annotate_last`] are allowed (they carry
    /// the Print flag and an appearance stream); a form field is refused, because the appearance of a field is
    /// drawn in the built-in face Helvetica, which cannot be embedded.
    pub fn set_pdfa(&mut self, level: Option<PdfaLevel>) {
        self.pdfa = level;
    }

    /// The PDF/UA level `render` conforms to; `None` (the default) writes an untagged file.
    pub fn pdfua(&self) -> Option<PdfuaLevel> {
        self.pdfua
    }

    /// Makes `render` write a tagged PDF 2.0 file that conforms to PDF/UA-2 (`Some`), or an untagged file (`None`,
    /// the default). Text, table cells, images and SVGs are marked content in a structure tree in block order
    /// (`Document`, `H1` to `H6`, `P`, `Table` with `TR`, `TH` and `TD`, `Figure`, `Link`); headers, footers, the
    /// shading and borders of tables and a repeated table header row are artifacts. The catalog gets `MarkInfo`,
    /// `ViewerPreferences` with `DisplayDocTitle`, and the XMP stream the PDF/UA identification (also in PDF/A
    /// mode, in the same packet). Link annotations get `/Contents`, `/StructParent` and the Print flag. Roles
    /// are set with [`Document::heading_last`], [`Document::alt_last`] and [`Document::artifact_last`], which
    /// are accepted and ignored while this is off.
    ///
    /// `render` fails with [`Error::BadPdfUa`], naming the block, for text, a table, an SVG with text, a header or
    /// footer in a built-in face (fonts must be embedded: use an added font), a missing [`Metadata::title`] or
    /// [`Metadata::language`], an image or SVG with neither alternative text nor [`Document::artifact_last`], a
    /// heading level that skips (the first is H1), a heading with no text, a link on a block with no text or
    /// alternative text (a decorative block cannot be a link), and a character the added font has no glyph for.
    /// The checks are for presence, not quality. A clone keeps the level and the roles.
    ///
    /// Annotations and form fields are tagged: a note or text-markup annotation is an `Annot` element and a field
    /// a `Form` element, each holding an object reference to its annotation or widget (`/StructParent` and the
    /// parent tree), placed in reading order after the block it belongs to. A field needs a tooltip (its `/TU`,
    /// repeated as `/Contents`), and only check boxes and radio buttons are accepted: the text of a text field
    /// or a drop-down is drawn and typed in the built-in face Helvetica, which PDF/UA requires to be embedded, so
    /// they fail `render` with [`Error::BadPdfUa`].
    pub fn set_pdfua(&mut self, level: Option<PdfuaLevel>) {
        self.pdfua = level;
    }

    /// The encryption `render` applies; `None` (the default) writes the file in the clear.
    pub fn encryption(&self) -> Option<&Encryption> {
        self.encryption.as_ref()
    }

    /// Makes `render` encrypt the file (`Some`: AES-256, standard security handler revision 6, see [`Encryption`]) or
    /// write it in the clear (`None`, the default; a document that never calls this renders as before). Fails with
    /// [`Error::BadEncryption`], leaving the settings as they were, for a password that is too long or has a control
    /// character, an empty user password with unrestricted [`Permissions`], and restricted permissions whose owner
    /// password is empty or equal to the user password (the owner is then the user, so nothing is restricted).
    ///
    /// `render` refuses PDF/A mode ([`Document::set_pdfa`]) with [`Error::BadPdfa`], since PDF/A forbids encryption.
    /// PDF/UA mode ([`Document::set_pdfua`]) is fine with any permissions: [`Permissions::ACCESSIBILITY`] is always
    /// granted, so assistive technology can always read the file. A clone keeps the encryption.
    pub fn set_encryption(&mut self, encryption: Option<Encryption>) -> Result<(), Error> {
        if let Some(e) = &encryption {
            e.check()?;
        }
        self.encryption = encryption;
        Ok(())
    }

    /// The index of the last block if it satisfies `ok`, for a role. Fails with [`Error::BadPdfUa`] if there is
    /// no block, `ok` is false (`wanted` says what the call takes) or the block already has a role.
    fn role_target(&self, call: &str, wanted: &str, ok: fn(&Block) -> bool) -> Result<usize, Error> {
        let Some(i) = self.blocks.len().checked_sub(1) else {
            return Err(Error::BadPdfUa(format!("{call}: there is no block")));
        };
        if !ok(&self.blocks[i]) {
            return Err(Error::BadPdfUa(format!("{call}: the last block (block {i}) is not {wanted}")));
        }
        if let Some((_, r)) = self.roles.last().filter(|(b, _)| *b == i) {
            return Err(Error::BadPdfUa(format!("{call}: block {i} already has a role ({})", r.describe())));
        }
        Ok(i)
    }

    /// Makes the most recently added text block a heading of `level` 1 to 6 (the default is a paragraph). Fails
    /// with [`Error::BadPdfUa`], leaving the document unchanged, if the level is outside 1 to 6, there is no block,
    /// the last block is not text, or it already has a role. Whether the levels in order are valid (no skipped
    /// level, the first is 1) is checked by `render` in PDF/UA mode. Accepted and ignored while PDF/UA is off.
    pub fn heading_last(&mut self, level: u8) -> Result<(), Error> {
        if !(1..=6).contains(&level) {
            return Err(Error::BadPdfUa(format!("heading_last: level {level} is not 1 to 6")));
        }
        let i = self.role_target("heading_last", "a text block", |b| matches!(b, Block::Text { .. } | Block::FontText { .. }))?;
        self.roles.push((i, Role::Heading(level)));
        Ok(())
    }

    /// Gives the most recently added image or SVG block alternative text: 1 to [`MAX_ALT_BYTES`] bytes, not
    /// blank, with no control character but TAB, LF and CR. Fails with [`Error::BadPdfUa`], leaving the document
    /// unchanged, if the text is invalid, there is no block, the last block is not an image or an SVG, or it
    /// already has a role. Accepted and ignored while PDF/UA is off.
    pub fn alt_last(&mut self, text: &str) -> Result<(), Error> {
        check_alt(text)?;
        let i = self.role_target("alt_last", "an image or svg block", |b| matches!(b, Block::Image { .. } | Block::Svg { .. }))?;
        self.roles.push((i, Role::Alt(text.to_string())));
        Ok(())
    }

    /// Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by assistive
    /// technology (a decorative block cannot be a link). Fails with [`Error::BadPdfUa`], leaving the document
    /// unchanged, if there is no block, the last block is not an image, an SVG or text, or it already has a role.
    /// Accepted and ignored while PDF/UA is off.
    pub fn artifact_last(&mut self) -> Result<(), Error> {
        let i = self.role_target("artifact_last", "an image, svg or text block", |b| {
            matches!(b, Block::Text { .. } | Block::FontText { .. } | Block::Image { .. } | Block::Svg { .. })
        })?;
        self.roles.push((i, Role::Artifact));
        Ok(())
    }

    /// Styles the most recently added text block (a [`Block::Text`] or [`Block::FontText`], with `add_text` or HTML):
    /// alignment, colour, underline, strike-through, letter spacing and line height. A second call on the same block
    /// replaces the first. Header and footer bands, tables and form fields are not styled.
    ///
    /// Fails with [`Error::BadDimension`], leaving the document unchanged, if a value of `style` is out of range
    /// (see [`TextStyle`]), there is no block, or the last block is not text. `render` checks the values again, and
    /// fails with [`Error::BadDimension`] for a line height that makes one line taller than the text area.
    pub fn style_last(&mut self, style: TextStyle) -> Result<&mut Self, Error> {
        style.check()?;
        let Some(i) = self.blocks.len().checked_sub(1) else {
            return Err(Error::BadDimension("style_last: there is no block".into()));
        };
        if !matches!(self.blocks[i], Block::Text { .. } | Block::FontText { .. }) {
            return Err(Error::BadDimension(format!("style_last: the last block (block {i}) is not a text block")));
        }
        match self.styles.last_mut() {
            Some((b, s)) if *b == i => *s = style,
            _ => self.styles.push((i, style)),
        }
        Ok(self)
    }

    /// Adds a decoded [`Image`], `width` points wide. Its data counts toward `max_content_bytes` when the document
    /// renders, not now; [`Document::add_png`] checks a PNG against the limit before it decodes it.
    pub fn add_image(&mut self, image: Image, width: f32) -> &mut Self {
        self.add(Block::Image { image, width })
    }

    /// Bytes of image data the document can still hold: `max_content_bytes` less the images it has.
    pub(crate) fn image_room(&self) -> usize {
        self.limits.max_content_bytes.saturating_sub(self.image_held)
    }

    /// Decodes a PNG as [`Image::png`] does and adds it, `width` points wide, like [`Document::add_image`]. A PNG
    /// decodes to many times its size, and image data counts toward `max_content_bytes` when the document renders,
    /// so one whose pixels and soft mask would pass what `max_content_bytes` leaves after the image data the
    /// document already holds is refused from its header, before it is inflated. Call [`Document::set_limits`]
    /// first. Fails with [`Error::BadPng`], leaving the document unchanged.
    pub fn add_png(&mut self, png: &[u8], width: f32) -> Result<(), Error> {
        let image = Image::png_within(png, self.image_room() as u64)?;
        self.add_image(image, width);
        Ok(())
    }

    /// Adds a parsed [`Svg`] as vector graphics, `width` points wide (scaled down to the text area when wider)
    /// and as tall as its aspect ratio makes it. It is placed like an image: at the left margin, on a new page
    /// when it does not fit, with 8 pt below it. A document without an SVG renders as before.
    ///
    /// The SVG is not checked against [`MAX_DOCUMENT_SVG_ELEMENTS`], [`MAX_DOCUMENT_SVG_SEGMENTS`] and
    /// [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`]: you hold it already, as with [`Document::add_image`]. It still counts
    /// toward them for what is added later. Use [`Document::try_add_svg`] for one that came from outside.
    pub fn add_svg(&mut self, svg: Svg, width: f32) -> &mut Self {
        self.add(Block::Svg { svg, width })
    }

    /// Adds a parsed [`Svg`] like [`Document::add_svg`], unless the SVGs of this document together would pass
    /// [`MAX_DOCUMENT_SVG_ELEMENTS`] elements, [`MAX_DOCUMENT_SVG_SEGMENTS`] path segments or
    /// [`MAX_DOCUMENT_SVG_CLIP_SEGMENTS`] clip-path segments, counted as for one SVG (after `use` expansion) and per
    /// block, so one `Svg` added twice counts twice. A parsed SVG is held in memory as everything it expands to, so
    /// a document that took any number of them could hold gigabytes before `render` applies `max_content_bytes`.
    /// Fails with [`Error::BadSvg`], leaving the document unchanged.
    pub fn try_add_svg(&mut self, svg: Svg, width: f32) -> Result<(), Error> {
        self.svg_held.check(&svg)?;
        self.add_svg(svg, width);
        Ok(())
    }

    pub fn add_page_break(&mut self) -> &mut Self {
        self.add(Block::PageBreak)
    }

    /// Names the place of the next content (the top of the next text line, table, image or svg) as an anchor for
    /// [`Link::Anchor`]. Add it before the block it names. The name is checked by `render`.
    pub fn add_anchor(&mut self, name: &str) -> &mut Self {
        self.add(Block::Anchor { name: name.to_string() })
    }

    /// Adds a bookmark for the place of the next content (as [`Document::add_anchor`]). `level` is 1 to 8: the
    /// first bookmark is level 1 and each next one is at most one level deeper than the one before. The title
    /// and level are checked by `render`.
    pub fn add_bookmark(&mut self, title: &str, level: u8) -> &mut Self {
        self.add(Block::Bookmark { title: title.to_string(), level })
    }

    /// Makes the most recently added block a link to `link`: the whole text block, image or svg is clickable. Fails
    /// with [`Error::BadLink`], leaving the document unchanged, if `link` is not valid, there is no block, the
    /// last block is not text, an image or an svg, or it is already a link. A link to an anchor is resolved by `render`.
    pub fn link_last(&mut self, link: Link) -> Result<(), Error> {
        link.check()?;
        let Some(i) = self.blocks.len().checked_sub(1) else {
            return Err(Error::BadLink("there is no block to link".into()));
        };
        if !matches!(self.blocks[i], Block::Text { .. } | Block::FontText { .. } | Block::Image { .. } | Block::Svg { .. }) {
            return Err(Error::BadLink("the last block is not text, an image or an svg".into()));
        }
        if self.links.last().is_some_and(|(b, _)| *b == i) {
            return Err(Error::BadLink("the last block is already a link".into()));
        }
        self.links.push((i, link));
        Ok(())
    }

    /// Adds an annotation to the most recently added block. `contents` is its text (1 to
    /// [`MAX_ANNOT_CONTENTS_BYTES`] bytes, not blank, no control character but TAB, LF and CR).
    ///
    /// [`AnnotKind::Highlight`], [`AnnotKind::Underline`] and [`AnnotKind::StrikeOut`] mark the lines of a text
    /// block that has some text (one annotation per page it spans, with a quad per line) and may be combined with a
    /// link. [`AnnotKind::Note`] puts a 20 x 20 pt note icon in the left margin, level with the top of a text,
    /// image or svg block. A block takes at most one annotation of each kind. Every annotation has an appearance
    /// stream and the Print flag; none carries a date.
    ///
    /// Fails with [`Error::BadAnnotation`], leaving the document unchanged, if `contents` is not valid, there is
    /// no block, the last block is of the wrong kind or already has an annotation of this kind (or
    /// [`MAX_ANNOTS_PER_BLOCK`] annotations).
    pub fn annotate_last(&mut self, kind: AnnotKind, contents: &str) -> Result<(), Error> {
        forms::check_contents(contents)?;
        let bad = |m: String| Err(Error::BadAnnotation(m));
        let Some(i) = self.blocks.len().checked_sub(1) else {
            return bad("there is no block to annotate".into());
        };
        match (&self.blocks[i], kind.is_markup()) {
            (Block::Text { text, .. } | Block::FontText { text, .. }, true) if text.trim().is_empty() => {
                return bad(format!("block {i} has no text to mark"));
            }
            (Block::Text { .. } | Block::FontText { .. }, true) => {}
            (_, true) => return bad(format!("block {i} is not a text block, which text markup needs")),
            (Block::Text { .. } | Block::FontText { .. } | Block::Image { .. } | Block::Svg { .. }, false) => {}
            (_, false) => return bad(format!("block {i} is not text, an image or an svg, which a note needs")),
        }
        let held = self.annots.iter().rev().take_while(|a| a.0 == i).collect::<Vec<_>>();
        if held.iter().any(|a| a.1 == kind) {
            return bad(format!("block {i} already has a {kind:?} annotation"));
        }
        if held.len() >= MAX_ANNOTS_PER_BLOCK {
            return bad(format!("block {i} already has {MAX_ANNOTS_PER_BLOCK} annotations"));
        }
        self.annots.push((i, kind, contents.to_string()));
        Ok(())
    }

    /// Adds a form field as a block: a text field, check box, radio button, drop-down list, list box, push button or
    /// signature field, `width` by `height` points, at the left margin (on a new page if it does not fit), with 8 pt
    /// below it. Radio buttons with the same group name form one group. Every field has an appearance stream, so it
    /// looks right in any viewer, and `render` writes the `AcroForm` dictionary. The rules (see [`Field`] and
    /// [`Error::BadField`]) are checked by `render`. The only actions written are those of a push button
    /// ([`ButtonAction`]: submit, reset, open a URI); a script is never written. A signature field is an unsigned
    /// placeholder that a viewer or an external signing tool (Acrobat, pyHanko, LibreOffice) fills in. A field
    /// cannot be linked, anchored or annotated.
    pub fn add_field(&mut self, field: Field) -> &mut Self {
        self.add(Block::Field(field))
    }

    /// Gives an added font a name that the CSS `font-family` of [`Document::add_html`] can use: 1 to 64 bytes
    /// with no control character, comma, quote or backslash. Names compare without regard to ASCII case or to runs
    /// of white space. A regular and a bold face of one family are two names, `Name` and `Name Bold`. A name that is
    /// also a built-in one (`Helvetica`, `Arial`, `sans-serif`, `Courier`, `monospace`) takes precedence over it.
    ///
    /// Fails with [`Error::BadFont`], leaving the document unchanged, if the name is not valid or is already
    /// taken, `font` is not a font of this document, or the document already holds 256 names.
    pub fn name_font(&mut self, name: &str, font: FontId) -> Result<(), Error> {
        html::name_font(self, name, font)
    }

    /// Parses `html`, a page or a fragment, and appends its blocks to the document, in order. The accepted subset
    /// of HTML and CSS and what each element becomes is in `docs/design/html-css.md`: headings, paragraphs, line
    /// breaks, lists, rules, tables, `data:` JPEG, PNG and SVG images, inline `svg`, links, anchors, form controls and
    /// page breaks. Everything else is rejected by name and line, and nothing is read from files or the network. A PNG
    /// that would decode to more than `Limits::max_content_bytes` leaves after the image data the document already
    /// holds is rejected before it is inflated. `title` and `html lang` set the metadata title and language if the
    /// document has none.
    ///
    /// All-or-nothing: the page is parsed and converted completely before the document is touched, so on error the
    /// document (blocks, links, roles and metadata) is unchanged. Fails with [`Error::BadHtml`]. The blocks are
    /// then checked like hand-added ones by `render` (a duplicate anchor, a field name, a PDF/UA rule).
    pub fn add_html(&mut self, html: &str, options: &HtmlOptions) -> Result<(), Error> {
        html::add_html(self, html, options)
    }

    /// Checks anchors, links to anchors and bookmarks before layout.
    fn check_nav(&self) -> Result<(), Error> {
        let mut names = BTreeSet::new();
        let (mut n, mut prev) = (0usize, 0u8);
        for b in &self.blocks {
            match b {
                Block::Anchor { name } => {
                    check_anchor_name(name)?;
                    if !names.insert(name.as_str()) {
                        return Err(Error::BadLink(format!("anchor {name:?} is added twice")));
                    }
                }
                Block::Bookmark { title, level } => {
                    n += 1;
                    check_bookmark_title(n, title)?;
                    if !(1..=MAX_BOOKMARK_LEVEL).contains(level) {
                        return Err(Error::BadBookmark(format!("bookmark {n}: level {level} is not 1 to {MAX_BOOKMARK_LEVEL}")));
                    }
                    if *level > prev + 1 {
                        return Err(Error::BadBookmark(format!(
                            "bookmark {n}: level {level} follows level {prev}; a level is at most one deeper than the one before (the first is 1)"
                        )));
                    }
                    prev = *level;
                }
                _ => {}
            }
        }
        for (_, l) in &self.links {
            if let Link::Anchor(name) = l {
                if !names.contains(name.as_str()) {
                    return Err(Error::BadLink(format!("no anchor named {name:?}")));
                }
            }
        }
        Ok(())
    }

    /// PDF/A mode: refuses what cannot be embedded, naming it. Checked before layout, so a refused document
    /// costs none. Everything else PDF/A-4 requires is written by `render` for every document it writes.
    fn check_pdfa(&self) -> Result<(), Error> {
        let bad = |m: String| Err(Error::BadPdfa(m));
        if self.encryption.is_some() {
            return bad("the document is encrypted, which PDF/A forbids (the trailer may not have an Encrypt entry); remove the encryption with set_encryption(None) or turn PDF/A off".into());
        }
        for (i, b) in self.blocks.iter().enumerate() {
            match b {
                Block::Text { .. } => {
                    return bad(format!("block {i} (text) is set in a built-in face, which PDF/A requires to be embedded and pdfgen does not embed; add a TrueType font with add_font and set the text in it"))
                }
                Block::Table(_) => {
                    return bad(format!("block {i} (table) is set in a built-in face, which PDF/A requires to be embedded and pdfgen does not embed; add a TrueType font with add_font and use add_table_with_font"))
                }
                Block::Svg { svg, .. } if svg.has_text() => {
                    return bad(format!("block {i} (svg) has text, which is drawn in a built-in face that PDF/A requires to be embedded and pdfgen does not embed; remove the text elements"))
                }
                Block::Field(_) => {
                    return bad(format!("block {i} (field) draws its text in the built-in face Helvetica, which PDF/A requires to be embedded and pdfgen does not embed; remove the form field"))
                }
                _ => {}
            }
        }
        for (name, band) in [("header", &self.header_footer.header), ("footer", &self.header_footer.footer)] {
            if band.has_text() && matches!(band.font, FontRef::Standard(_)) {
                return bad(format!("the {name} band has text in a built-in face, which PDF/A requires to be embedded and pdfgen does not embed; set Band::font to an added font"));
            }
        }
        Ok(())
    }

    /// The role of block `i`, if one was set.
    fn role_at(&self, i: usize) -> Option<&Role> {
        self.roles.binary_search_by_key(&i, |(b, _)| *b).ok().map(|k| &self.roles[k].1)
    }

    /// PDF/UA mode: refuses what cannot be a PDF/UA-2 file, naming the block, in the order of the table of
    /// `docs/design/pdfua.md` section 2. Checked before layout, so a refused document costs none. The check is
    /// for presence: a heading that is not a heading, or poor alternative text, passes.
    fn check_pdfua(&self) -> Result<(), Error> {
        let bad = |m: String| Err(Error::BadPdfUa(m));
        for (i, b) in self.blocks.iter().enumerate() {
            match b {
                Block::Text { .. } => {
                    return bad(format!("block {i} (text) is set in a built-in face, which PDF/UA requires to be embedded and pdfgen does not embed; add a TrueType font with add_font and set the text in it"))
                }
                Block::Table(_) => {
                    return bad(format!("block {i} (table) is set in a built-in face, which PDF/UA requires to be embedded and pdfgen does not embed; add a TrueType font with add_font and use add_table_with_font"))
                }
                Block::Svg { svg, .. } if svg.has_text() => {
                    return bad(format!("block {i} (svg) has text, which is drawn in a built-in face that PDF/UA requires to be embedded and pdfgen does not embed; remove the text elements"))
                }
                _ => {}
            }
        }
        for (name, band) in [("header", &self.header_footer.header), ("footer", &self.header_footer.footer)] {
            if band.has_text() && matches!(band.font, FontRef::Standard(_)) {
                return bad(format!("the {name} band has text in a built-in face, which PDF/UA requires to be embedded and pdfgen does not embed; set Band::font to an added font"));
            }
        }
        if self.metadata.title.is_none() {
            return bad("the document has no title; PDF/UA requires one (the XMP dc:title and DisplayDocTitle); set Metadata::title".into());
        }
        if self.metadata.language.is_none() {
            return bad("the document has no language; PDF/UA requires one; set Metadata::language".into());
        }
        for (i, b) in self.blocks.iter().enumerate() {
            let kind = match b {
                Block::Image { .. } => "image",
                Block::Svg { .. } => "svg",
                _ => continue,
            };
            if !matches!(self.role_at(i), Some(Role::Alt(_) | Role::Artifact)) {
                return bad(format!("block {i} ({kind}) has neither alternative text nor a decorative mark; call alt_last to describe it or artifact_last to mark it decorative"));
            }
        }
        let mut prev = 0u8;
        for (i, b) in self.blocks.iter().enumerate() {
            let (Block::Text { text, .. } | Block::FontText { text, .. }, Some(Role::Heading(level))) = (b, self.role_at(i)) else { continue };
            if text.trim().is_empty() {
                return bad(format!("block {i} (text) is a heading with no text"));
            }
            if *level > prev + 1 {
                let before = if prev == 0 { "the first heading".to_string() } else { format!("a heading after H{prev}") };
                return bad(format!("block {i} (text) is H{level}, but {before} may be at most H{}; PDF/UA forbids skipped heading levels and the first heading is H1", prev + 1));
            }
            prev = *level;
        }
        for (i, _) in &self.links {
            let (kind, named) = match (&self.blocks[*i], self.role_at(*i)) {
                (Block::Text { text, .. } | Block::FontText { text, .. }, role) => ("text", !text.trim().is_empty() && role != Some(&Role::Artifact)),
                (Block::Image { .. }, role) => ("image", matches!(role, Some(Role::Alt(_)))),
                (Block::Svg { .. }, role) => ("svg", matches!(role, Some(Role::Alt(_)))),
                _ => continue,
            };
            if !named {
                return bad(format!("block {i} ({kind}) is a link but has no text or alternative text for the annotation's /Contents (a decorative block cannot be a link)"));
            }
        }
        for (i, b) in self.blocks.iter().enumerate() {
            if let Block::Field(f) = b {
                let name = match &f.kind {
                    FieldKind::Radio { group, .. } => group,
                    _ => &f.name,
                };
                if matches!(f.kind, FieldKind::Text { .. } | FieldKind::Dropdown { .. } | FieldKind::ListBox { .. } | FieldKind::PushButton { .. }) {
                    return bad(format!("block {i} (field {name:?}) is a text field, drop-down, list box or push button, whose text is drawn (and typed) in the built-in face Helvetica, which PDF/UA requires to be embedded and pdfgen does not embed; use a check box, radio button or signature field, or turn PDF/UA off"));
                }
                if f.tooltip.is_none() {
                    return bad(format!("block {i} (field {name:?}) has no tooltip; PDF/UA requires a description for a form field (set Field::tooltip)"));
                }
            }
        }
        Ok(())
    }

    /// Index into `self.fonts` for `id`, or [`Error::BadFont`] if this document does not hold that font.
    fn font_index(&self, id: FontId) -> Result<usize, Error> {
        match self.fonts.get(id.index as usize) {
            Some(f) if f.uid == id.uid => Ok(id.index as usize),
            _ => Err(Error::BadFont("font id does not belong to this document".into())),
        }
    }

    /// The width in points of `text` at `size` in `font`; [`Error::BadFont`] if `font` is not of this document.
    pub fn text_width(&self, font: impl Into<FontRef>, text: &str, size: f32) -> Result<f32, Error> {
        match font.into() {
            FontRef::Standard(f) => Ok(f.text_width(text, size)),
            FontRef::Custom(id) => {
                let i = self.font_index(id)?;
                let mut g = truetype::Glyphs::new(&self.fonts[i].data)?;
                Ok(text.chars().map(|c| u64::from(g.glyph(c).1.max(1))).sum::<u64>() as f32 * size / 1000.0)
            }
        }
    }

    /// The PostScript name of `font`; [`Error::BadFont`] if `font` is not of this document.
    pub fn font_name(&self, font: impl Into<FontRef>) -> Result<&str, Error> {
        match font.into() {
            FontRef::Standard(f) => Ok(f.base_name()),
            FontRef::Custom(id) => Ok(&self.fonts[self.font_index(id)?].info.ps_name),
        }
    }

    /// Lay out all blocks and serialise a PDF 2.0 file.
    ///
    /// Fails with [`Error::BadDimension`] before any layout if a text size is not in `[1, 618.33]` on the default page (the text height / 1.2, at most 1000; one line
    /// as tall as the page's text area), a table font size is not in `[1, 1000]`, a column width is not
    /// finite and above 8 (twice the cell padding), the columns together reach beyond x = 32767, a table
    /// has more than `max_columns` columns (default 256), or an image or svg width is not positive and finite. An image or svg wider than the text
    /// area is scaled down.
    ///
    /// Fails with [`Error::RowTooTall`] if a table row, together with the table's header if it has one,
    /// is taller than a page.
    ///
    /// Fails with [`Error::BadDimension`] during layout if an image or svg would render with a side that
    /// underflows to zero.
    ///
    /// Fails with [`Error::TooLarge`] if the layout needs more pages than `max_pages` or more bytes of
    /// uncompressed page content, image data and font files used than `max_content_bytes` (see [`Limits`];
    /// the defaults are 10 000 pages and 256 MiB). Layout stops as soon as a limit is passed, and the page
    /// content never holds more than `max_content_bytes`.
    ///
    /// Fails with [`Error::BadFont`] if a text block uses a [`FontId`] from another document, or if a used
    /// font's glyph data is malformed in a way only subsetting can see.
    ///
    /// Fails with [`Error::BadLink`] or [`Error::BadBookmark`] before any layout for an anchor or bookmark that
    /// is not valid, an anchor name added twice, or a link to an anchor that was never added.
    ///
    /// In PDF/A mode ([`Document::set_pdfa`]) fails with [`Error::BadPdfa`] before any layout for a text block
    /// or table in a built-in face, a header or footer band with text in a built-in face, or an SVG with text,
    /// and during layout for a character an added font has no glyph for.
    ///
    /// In PDF/UA mode ([`Document::set_pdfua`]) fails with [`Error::BadPdfUa`] before any layout for what cannot
    /// be a tagged PDF/UA-2 file (see that method), and during layout for a character an added font has no glyph
    /// for.
    ///
    /// Fails with [`Error::BadField`] before any layout for a field that breaks a rule (see [`Field`] and
    /// [`Document::add_field`]); in PDF/A mode with [`Error::BadPdfa`] for any field.
    ///
    /// With [`Document::set_encryption`] the strings and streams are encrypted as they are written, so two renders of
    /// one document differ (a fresh file key, salts and IVs each time; an unencrypted document is the same bytes
    /// every time). Fails with [`Error::BadEncryption`] if the operating system gives no random bytes, and with
    /// [`Error::BadPdfa`] in PDF/A mode, which forbids encryption.
    pub fn render(&self) -> Result<Vec<u8>, Error> {
        let mut failure = None;
        let out = self.render_with_entropy(&mut |bytes: &mut [u8]| {
            if let Err(e) = getrandom::fill(bytes) {
                failure.get_or_insert(e);
                bytes.fill(0);
            }
        });
        match failure {
            Some(e) => Err(Error::BadEncryption(format!("the operating system gave no random bytes: {e}"))),
            None => out,
        }
    }

    /// `render` with the random bytes of an encrypted file (its key, salts and IVs) taken from `entropy`, which fills
    /// the slice it is given. For tests that pin the randomness: a fixed source makes the output repeatable. **A
    /// source that is not random gives a file that is not secure**, so never use this for a file that matters.
    /// `entropy` is never called for an unencrypted document.
    #[doc(hidden)]
    pub fn render_with_entropy(&self, entropy: &mut dyn FnMut(&mut [u8])) -> Result<Vec<u8>, Error> {
        self.check_nav()?;
        forms::check_fields(&self.blocks, self.page.text_w(), self.page.text_h())?;
        if self.pdfa.is_some() {
            self.check_pdfa()?;
        }
        if self.pdfua.is_some() {
            self.check_pdfua()?;
        }
        for b in &self.blocks {
            match b {
                Block::Text { size, .. } => check_dim("text size", *size, MIN_FONT_SIZE, self.page.max_text_size())?,
                Block::FontText { font, size, .. } => {
                    self.font_index(*font)?;
                    check_dim("text size", *size, MIN_FONT_SIZE, self.page.max_text_size())?
                }
                Block::Table(t) => check_table_dims(t, self.limits.max_columns, self.page.margin_left)?,
                Block::FontTable { table, font } => {
                    self.font_index(*font)?;
                    check_table_dims(table, self.limits.max_columns, self.page.margin_left)?
                }
                Block::Image { width, .. } => check_dim("image width", *width, 0.0, f32::MAX)?,
                Block::Svg { width, .. } => check_dim("svg width", *width, 0.0, f32::MAX)?,
                Block::PageBreak => {}
                Block::Anchor { .. } | Block::Bookmark { .. } => {}
                Block::Field(_) => {}
            }
        }
        for (i, s) in &self.styles {
            s.check()?;
            if let Block::Text { size, .. } | Block::FontText { size, .. } = &self.blocks[*i] {
                let line = size * s.leading();
                if s.line_height != 0.0 && line > self.page.text_h() {
                    return Err(Error::BadDimension(format!(
                        "block {i}: a line of {size} pt text at line height {} is {line} pt, taller than the {} pt text area",
                        s.leading(),
                        self.page.text_h()
                    )));
                }
            }
        }
        let fonts = self
            .fonts
            .iter()
            .map(|f| Ok(FontRt { data: &f.data, info: &f.info, glyphs: truetype::Glyphs::new(&f.data)?, referenced: false, gids: BTreeSet::new(), unicode: BTreeMap::new() }))
            .collect::<Result<Vec<_>, Error>>()?;
        let mut lay = Layout::new(fonts, self.limits, self.page);
        // PDF/A and PDF/UA always have an XMP stream, even with no metadata.
        lay.metadata = if self.metadata.is_empty() && self.pdfa.is_none() && self.pdfua.is_none() { None } else { Some(&self.metadata) };
        lay.pdfa = self.pdfa.is_some();
        if self.pdfua.is_some() {
            lay.enable_ua();
        }
        let (mut next_link, mut next_role) = (0, 0);
        let mut next_annot = 0;
        let (mut next_style, plain) = (0, TextStyle::default());
        for (i, b) in self.blocks.iter().enumerate() {
            let style = self.styles.get(next_style).filter(|(at, _)| *at == i).map_or(&plain, |(_, s)| {
                next_style += 1;
                s
            });
            let role = self.roles.get(next_role).filter(|(at, _)| *at == i).map(|(_, r)| {
                next_role += 1;
                r
            });
            if let Some((_, l)) = self.links.get(next_link).filter(|(at, _)| *at == i) {
                lay.links.push(l);
                lay.link_recs.push(NONE);
                if lay.ua {
                    lay.link_contents.push(ua_link_contents(b, role));
                }
                lay.active = Some(lay.links.len() - 1);
                next_link += 1;
            }
            let held = self.annots[next_annot..].iter().take_while(|a| a.0 == i).count();
            lay.begin_annots(&self.annots[next_annot..next_annot + held]);
            next_annot += held;
            if lay.ua {
                match (b, role) {
                    (_, Some(Role::Artifact)) => lay.mc = Mc::Artifact,
                    (Block::Text { .. } | Block::FontText { .. }, Some(Role::Heading(l))) => {
                        lay.begin(Sk::Heading(*l), Mc::Content(HEADING_TAGS[usize::from(*l) - 1]), 0)
                    }
                    (Block::Text { .. } | Block::FontText { .. }, _) => lay.begin(Sk::P, Mc::Content("P"), 0),
                    (Block::Table(_) | Block::FontTable { .. }, _) => lay.begin(Sk::Table, Mc::Off, 0),
                    (Block::Image { .. } | Block::Svg { .. }, Some(Role::Alt(a))) => {
                        lay.nav_bytes += pdf_text_string(a).len();
                        lay.alts.push(a.as_str());
                        lay.begin(Sk::Figure, Mc::Content("Figure"), (lay.alts.len() - 1) as u32)
                    }
                    _ => {}
                }
            }
            match b {
                Block::Text { text, font, size } => lay.text(text, Face::Std(*font), *size, style)?,
                Block::FontText { text, font, size } => {
                    if lay.pdfa || lay.ua {
                        lay.at = format!("block {i} (text)");
                    }
                    lay.text(text, Face::Custom(self.font_index(*font)?), *size, style)?
                }
                Block::Table(t) => lay.table(t, None)?,
                Block::FontTable { table, font } => {
                    if lay.pdfa || lay.ua {
                        lay.at = format!("block {i} (table)");
                    }
                    lay.table(table, Some(self.font_index(*font)?))?
                }
                Block::Image { image, width } => lay.image(image, *width)?,
                Block::Svg { svg, width } => lay.svg(svg, *width)?,
                Block::PageBreak => lay.new_page()?,
                Block::Anchor { name } => lay.mark(MarkKind::Anchor(name))?,
                Block::Bookmark { title, level } => lay.mark(MarkKind::Bookmark { title, level: *level })?,
                Block::Field(f) => lay.field(f)?,
            }
            lay.end_block();
            lay.end_annots();
            lay.active = None;
        }
        let (page, top) = (lay.last(), lay.y);
        lay.place_marks(page, top);
        let hf = &self.header_footer;
        if hf.header.has_text() || hf.footer.has_text() {
            let face = |b: &Band| -> Result<Face, Error> {
                Ok(match b.font {
                    FontRef::Standard(f) => Face::Std(f),
                    FontRef::Custom(id) => Face::Custom(self.font_index(id)?),
                })
            };
            lay.decorate(hf, [face(&hf.header)?, face(&hf.footer)?])?;
        }
        lay.finish(self.encryption.as_ref().map(|e| Crypt::new(e, entropy)))
    }
}

/// `v` must be finite, positive, at least `min` and at most `max`.
fn check_dim(what: &str, v: f32, min: f32, max: f32) -> Result<(), Error> {
    if v.is_finite() && v > 0.0 && v >= min && v <= max {
        Ok(())
    } else if min > 0.0 {
        Err(Error::BadDimension(format!("{what} must be at least {min} and at most {max}, got {v}")))
    } else {
        Err(Error::BadDimension(format!("{what} must be greater than 0 and at most {max}, got {v}")))
    }
}

fn check_table_dims(t: &Table, max_columns: usize, margin_left: f32) -> Result<(), Error> {
    if t.column_widths.len() > max_columns {
        return Err(Error::BadDimension(format!(
            "table has {} columns, more than {max_columns}",
            t.column_widths.len()
        )));
    }
    check_dim("table font size", t.font_size, MIN_FONT_SIZE, MAX_FONT_SIZE)?;
    for w in &t.column_widths {
        check_dim("column width", *w, 0.0, MAX_COORD)?;
        if *w <= 2.0 * CELL_PAD {
            return Err(Error::BadDimension(format!("column width must be above {}, got {w}", 2.0 * CELL_PAD)));
        }
    }
    let total: f32 = t.column_widths.iter().sum();
    let limit = MAX_COORD - margin_left;
    if !(total <= limit) {
        return Err(Error::BadDimension(format!("column widths add up to {total}, more than {limit}")));
    }
    Ok(())
}

/// Wraps each cell of `row` into its column and returns the lines plus the row height.
///
/// Wrapping stops at the first cell that already needs more than a page: the row is rejected as
/// [`Error::RowTooTall`] whatever its other cells hold, so they are neither wrapped nor allocated.
fn layout_cells(row: &[String], t: &Table, max_h: f32, mut width_of: impl FnMut(char) -> u32) -> (RowLines, f32) {
    let size = t.font_size;
    // One line more than fits a page: enough lines to be certain the row is too tall.
    let max_lines = (max_h / (size * LEADING)) as usize + 2;
    let mut cells = RowLines { lines: Vec::new(), ends: Vec::with_capacity(t.column_widths.len()) };
    let mut lines = 1;
    for (i, w) in t.column_widths.iter().enumerate() {
        let text = row.get(i).map(String::as_str).unwrap_or("");
        let n = if text.is_empty() {
            // What `wrap` returns for an empty text, without measuring the space or allocating a vector.
            cells.lines.push(String::new());
            1
        } else {
            let cell = wrap(text, size, w - 2.0 * CELL_PAD, max_lines, &mut width_of);
            let n = cell.len();
            cells.lines.extend(cell);
            n
        };
        cells.ends.push(cells.lines.len());
        lines = lines.max(n);
        if n >= max_lines {
            break;
        }
    }
    (cells, lines as f32 * size * LEADING + 2.0 * CELL_PAD)
}

/// The wrapped lines of the cells of one table row, one buffer for the row: cell `i` holds
/// `lines[ends[i - 1]..ends[i]]` (from 0 for the first).
struct RowLines {
    lines: Vec<String>,
    ends: Vec<usize>,
}

impl RowLines {
    fn cell(&self, i: usize) -> &[String] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.lines[start..self.ends[i]]
    }
}

struct PageBuf {
    content: Vec<u8>,
    images: Vec<usize>,
    /// Indices into `Layout::gs` of the opacity states the page uses.
    gs: Vec<usize>,
    /// Indices into `Layout::pats` of the gradient patterns the page uses.
    pats: Vec<usize>,
    /// MCIDs handed out on this page so far.
    mcid: u32,
}

/// A face for one block of text: a built-in font or the index of an added font.
#[derive(Clone, Copy)]
enum Face {
    Std(Font),
    Custom(usize),
}

/// How the content drawn next is marked in PDF/UA mode.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mc {
    /// Not marked (outside PDF/UA mode).
    Off,
    /// Part of the structure tree: a marked-content sequence tagged with the structure type and a new MCID.
    Content(&'static str),
    /// A page artifact (`/Artifact BMC`).
    Artifact,
    /// A pagination artifact of the header or footer band.
    Header,
    Footer,
}

/// How one line of styled text is drawn (see [`Layout::styled_line`]); [`Extra::NONE`] draws a line as it always was.
#[derive(Clone, Copy)]
struct Extra {
    /// Fill colour `0xRRGGBB`; `None` leaves the default black.
    rgb: Option<u32>,
    /// Letter spacing in points (`Tc`).
    tc: f32,
    /// Points added to every space of the line.
    space: f32,
}

impl Extra {
    const NONE: Extra = Extra { rgb: None, tc: 0.0, space: 0.0 };

    /// Whether the line needs its own `q` .. `Q`.
    fn wraps(&self) -> bool {
        self.rgb.is_some() || self.tc != 0.0 || self.space != 0.0
    }

    /// The `q` and colour operators before the line, if any.
    fn open(&self, out: &mut String) {
        if self.wraps() {
            out.push_str("q ");
            if let Some(c) = self.rgb {
                push_rg(out, c);
            }
        }
    }
}

/// Appends `r g b rg ` for `0xRRGGBB`, each component with at most three decimals.
fn push_rg(out: &mut String, rgb: u32) {
    for shift in [16u32, 8, 0] {
        let s = format!("{:.3}", f32::from((rgb >> shift) as u8) / 255.0);
        out.push_str(s.trim_end_matches('0').trim_end_matches('.'));
        out.push(' ');
    }
    out.push_str("rg ");
}

/// An added font during one `render`: glyph lookup plus what the pages used of it.
struct FontRt<'a> {
    data: &'a [u8],
    info: &'a truetype::FontInfo,
    glyphs: truetype::Glyphs<'a>,
    /// Some text block used this font, so it is written to the file.
    referenced: bool,
    /// Glyph ids written to a page; the font is subset to these.
    gids: BTreeSet<u16>,
    /// The character first written for each glyph id (not glyph 0), for the `ToUnicode` map.
    unicode: BTreeMap<u16, char>,
}

/// What a marker block names.
#[derive(Clone, Copy)]
enum MarkKind<'a> {
    Anchor(&'a str),
    Bookmark { title: &'a str, level: u8 },
}

/// An anchor or bookmark and, once content follows it, where it is.
struct Mark<'a> {
    kind: MarkKind<'a>,
    /// `(page index, top y, structure element record)`; the record is for a PDF/UA structure destination.
    place: (usize, f32, u32),
}

/// One clickable rectangle of a linked block (a text line or an image) on one page.
struct Quad {
    /// Index into `Layout::links`.
    link: usize,
    page: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

struct Layout<'a> {
    pages: Vec<PageBuf>,
    /// Content bytes of every page but the last.
    done_bytes: usize,
    y: f32,
    images: Vec<&'a Image>,
    /// Bytes of image data handed to `finish`; counted against `limits.max_content_bytes` with the page content.
    image_bytes: usize,
    fonts: Vec<FontRt<'a>>,
    /// Bytes of the font files text has used; counted against `limits.max_content_bytes` with the page content.
    font_bytes: usize,
    limits: Limits,
    page: PageSetup,
    /// Set by `render` when the document has any metadata.
    metadata: Option<&'a Metadata>,
    /// PDF/A mode: written by `finish` with an output intent and without the built-in fonts or `/Info`.
    pdfa: bool,
    /// PDF/A mode: what is being written (`block 3 (text)`, `the footer band`), for the error of a character the
    /// font has no glyph for.
    at: String,
    /// Anchors and bookmarks in document order; the first `marks_placed` have a place.
    marks: Vec<Mark<'a>>,
    marks_placed: usize,
    /// The links of the linked blocks laid out so far, and the one being laid out.
    links: Vec<&'a Link>,
    active: Option<usize>,
    quads: Vec<Quad>,
    /// Bytes charged for annotations and bookmarks; counted against `limits.max_content_bytes`.
    nav_bytes: usize,
    /// Distinct (fill, stroke) opacity pairs of the SVGs laid out so far, in ten-thousandths; each is an `ExtGState`.
    gs: Vec<(u16, u16)>,
    /// The dictionaries of the gradient patterns of the SVGs laid out so far (one object each), and their index by text.
    pats: Vec<String>,
    pat_map: std::collections::HashMap<u64, Vec<usize>>,
    /// PDF/UA mode: marked content and a structure tree are written (see `tagged`).
    ua: bool,
    /// How the content drawn next is marked; `Mc::Off` outside PDF/UA mode.
    mc: Mc,
    /// The structure records in reading order; the first is the `Document`.
    recs: Vec<Rec>,
    /// Alternative texts of the `Figure` records, by their `aux`.
    alts: Vec<&'a str>,
    /// The record marked content drawn now belongs to: a paragraph, a `Link`, a table cell.
    parent: u32,
    /// The record of the block being laid out (none for an artifact) and how many marked-content references
    /// it has so far.
    block_rec: Option<usize>,
    block_mcrs: usize,
    /// `marks_placed` when the block began: the markers placed since belong to it.
    marks_at_begin: usize,
    /// Per link of `links`: its `Link` record (`NONE` until it has one) and its encoded `/Contents` string.
    link_recs: Vec<u32>,
    link_contents: Vec<String>,
    /// The annotations of the blocks laid out so far and of the one being laid out (`active_annots`), and the
    /// rectangles they cover (see `forms`).
    annots: Vec<forms::AnnotRt<'a>>,
    aquads: Vec<forms::AQuad>,
    active_annots: std::ops::Range<usize>,
    /// The block being laid out has a note that has no place yet.
    note_pending: bool,
    /// The form fields laid out so far.
    fields: Vec<forms::FieldPlace<'a>>,
    /// A buffer the drawing code takes, fills and puts back, so an operator string costs no allocation per cell.
    scratch: String,
    /// Bit `Font::index()` is set for each of the eight built-in faces beyond the first four that text or an SVG has
    /// used: only those get a font object (see `finish`).
    std_faces: u16,
}

impl<'a> Layout<'a> {
    fn new(fonts: Vec<FontRt<'a>>, limits: Limits, page: PageSetup) -> Self {
        Layout {
            pages: vec![PageBuf { content: Vec::new(), images: Vec::new(), gs: Vec::new(), pats: Vec::new(), mcid: 0 }],
            done_bytes: 0,
            y: page.height - page.margin_top,
            images: Vec::new(),
            image_bytes: 0,
            fonts,
            font_bytes: 0,
            limits,
            page,
            metadata: None,
            pdfa: false,
            at: String::new(),
            marks: Vec::new(),
            marks_placed: 0,
            links: Vec::new(),
            active: None,
            quads: Vec::new(),
            nav_bytes: 0,
            gs: Vec::new(),
            pats: Vec::new(),
            pat_map: std::collections::HashMap::new(),
            ua: false,
            mc: Mc::Off,
            recs: Vec::new(),
            alts: Vec::new(),
            parent: 0,
            block_rec: None,
            block_mcrs: 0,
            marks_at_begin: 0,
            link_recs: Vec::new(),
            link_contents: Vec::new(),
            annots: Vec::new(),
            aquads: Vec::new(),
            active_annots: 0..0,
            note_pending: false,
            fields: Vec::new(),
            scratch: String::new(),
            std_faces: 0,
        }
    }

    fn at_top(&self) -> bool {
        self.y >= self.page.height - self.page.margin_top - 0.01
    }

    fn new_page(&mut self) -> Result<(), Error> {
        if self.pages.len() >= self.limits.max_pages {
            return Err(Error::TooLarge(format!("more than {} pages", self.limits.max_pages)));
        }
        self.done_bytes += self.cur().content.len();
        self.pages.push(PageBuf { content: Vec::new(), images: Vec::new(), gs: Vec::new(), pats: Vec::new(), mcid: 0 });
        self.y = self.page.height - self.page.margin_top;
        Ok(())
    }

    /// Bytes counted against `limits.max_content_bytes` so far: page content, image data and font files used.
    fn content_total(&self) -> usize {
        self.done_bytes + self.pages.last().map_or(0, |p| p.content.len()) + self.image_bytes + self.font_bytes + self.nav_bytes
    }

    fn too_large(&self) -> Error {
        Error::TooLarge(format!("page content, image data and fonts exceed {} bytes", self.limits.max_content_bytes))
    }

    /// Fails once the page content, image data and font files used so far pass `limits.max_content_bytes`.
    fn check_size(&self) -> Result<(), Error> {
        if self.content_total() > self.limits.max_content_bytes {
            return Err(self.too_large());
        }
        Ok(())
    }

    /// Fails with `TooLarge` if `n` more bytes on the current page would take the total past the cap.
    fn room(&self, n: usize) -> Result<(), Error> {
        if self.content_total().saturating_add(n) > self.limits.max_content_bytes {
            return Err(self.too_large());
        }
        Ok(())
    }

    /// Appends `bytes` to the current page, failing first with `TooLarge` if that would take the total past the
    /// cap, so a page buffer never holds more than the cap allows.
    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.room(bytes.len())?;
        self.cur().content.extend_from_slice(bytes);
        Ok(())
    }

    fn cur(&mut self) -> &mut PageBuf {
        self.pages.last_mut().unwrap()
    }

    fn last(&self) -> usize {
        self.pages.len() - 1
    }

    /// PDF/UA mode: turns marked content and the structure tree on, starting with the `Document` element.
    fn enable_ua(&mut self) {
        self.ua = true;
        self.recs.push(Rec { kind: Sk::Document, parent: NONE, page: NONE, aux: 0 });
    }

    /// Appends a structure record, charging its bytes to the content cap (the caller checks the size), and
    /// returns its index.
    fn push_rec(&mut self, kind: Sk, parent: u32, page: u32, aux: u32) -> u32 {
        self.nav_bytes += kind.cost();
        self.recs.push(Rec { kind, parent, page, aux });
        (self.recs.len() - 1) as u32
    }

    /// PDF/UA mode: opens the structure element `kind` of the block about to be laid out, a child of the
    /// `Document`, with `aux` its alternative text index if it is a figure. A linked block gets a `Link` element
    /// inside it (a table cannot be linked), and the marked content then belongs to that. `mc` is how content
    /// is marked until [`Layout::end_block`].
    fn begin(&mut self, kind: Sk, mc: Mc, aux: u32) {
        let el = self.push_rec(kind, 0, NONE, aux);
        self.block_rec = Some(el as usize);
        self.block_mcrs = 0;
        self.marks_at_begin = self.marks_placed;
        self.parent = el;
        if let (Some(l), false) = (self.active, kind == Sk::Table) {
            let link = self.push_rec(Sk::Link, el, NONE, 0);
            self.link_recs[l] = link;
            self.parent = link;
        }
        self.mc = mc;
    }

    /// PDF/UA mode: closes the block opened by [`Layout::begin`]. A paragraph or heading that wrote no line (its
    /// text is empty) and a table with no row are dropped from the tree rather than left as empty elements.
    fn end_block(&mut self) {
        self.mc = Mc::Off;
        self.parent = 0;
        let Some(el) = self.block_rec.take() else { return };
        let empty = match self.recs[el].kind {
            Sk::Table => self.recs.len() == el + 1,
            Sk::Figure => false,
            _ => self.block_mcrs == 0,
        };
        if empty {
            self.recs.truncate(el);
            // A bookmark or anchor placed in this block points at the `Document` instead.
            for m in &mut self.marks[self.marks_at_begin..self.marks_placed] {
                if m.place.2 == el as u32 {
                    m.place.2 = 0;
                }
            }
            if let Some(l) = self.active {
                self.link_recs[l] = NONE;
            }
        }
    }

    /// The marked-content operators around the next drawing on `page`: `("", "")` outside PDF/UA mode. Tagged
    /// content takes the next MCID of the page and a reference record.
    fn mc_wrap(&mut self, page: usize) -> (String, &'static str) {
        let pre = match self.mc {
            Mc::Off => {
                debug_assert!(!self.ua, "content drawn outside marked content in a tagged document");
                return (String::new(), "");
            }
            Mc::Content(tag) => {
                let mcid = self.pages[page].mcid;
                self.pages[page].mcid += 1;
                self.push_rec(Sk::Mcr, self.parent, page as u32, mcid);
                self.block_mcrs += 1;
                format!("/{tag} << /MCID {mcid} >> BDC\n")
            }
            Mc::Artifact => "/Artifact BMC\n".to_string(),
            Mc::Header => "/Artifact << /Type /Pagination /Subtype /Header >> BDC\n".to_string(),
            Mc::Footer => "/Artifact << /Type /Pagination /Subtype /Footer >> BDC\n".to_string(),
        };
        (pre, "EMC\n")
    }

    /// Adds an anchor or bookmark; its place is set by the next content. A bookmark is charged to the cap.
    fn mark(&mut self, kind: MarkKind<'a>) -> Result<(), Error> {
        if let MarkKind::Bookmark { title, .. } = kind {
            // PDF/UA writes a GoTo action with a structure destination (/SD) instead of /Dest.
            self.nav_bytes += 192 + if self.ua { 64 } else { 0 } + pdf_text_string(title).len();
            self.check_size()?;
        }
        self.marks.push(Mark { kind, place: (0, 0.0, 0) });
        Ok(())
    }

    /// Gives every marker without a place the top of the content about to be put on `page`.
    fn place_marks(&mut self, page: usize, top: f32) {
        // The element of the block being laid out, for a structure destination; the `Document` for decorative
        // content and for markers at the end of the document.
        let elem = self.block_rec.map_or(0, |r| r as u32);
        for m in &mut self.marks[self.marks_placed..] {
            m.place = (page, top, elem);
        }
        self.marks_placed = self.marks.len();
    }

    /// Records a clickable rectangle for the linked block being laid out, if there is one, and charges it to the
    /// cap (the caller checks the size).
    fn quad(&mut self, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.markup_quad(page, x0, y0, x1, y1);
        let Some(link) = self.active else { return };
        let first_on_page = self.quads.last().map_or(true, |q| q.link != link || q.page != page);
        self.nav_bytes += 96;
        if first_on_page {
            self.nav_bytes += 192
                + match self.links[link] {
                    Link::Uri(u) => pdf_text_string(u).len(),
                    Link::Anchor(_) => 0,
                };
            if self.ua {
                // The annotation's `/Contents` and `/StructParent`, and its `OBJR`.
                self.nav_bytes += 128 + self.link_contents[link].len() + Sk::Objr.cost();
            }
        }
        self.quads.push(Quad { link, page, x0, y0, x1, y1 });
    }

    /// Writes `s` in built-in `font` to page `page`.
    fn put_text(&mut self, page: usize, x: f32, y: f32, font: Font, size: f32, s: &str) -> Result<(), Error> {
        self.put_text_ex(page, x, y, font, size, s, &Extra::NONE)
    }

    /// [`Layout::put_text`] with a colour, letter spacing and extra word spacing (`Tc`, `Tw`) for the line, all inside
    /// `q` and `Q` so nothing leaks to the next line. With `Extra::NONE` the bytes are those of `put_text`.
    #[allow(clippy::too_many_arguments)]
    fn put_text_ex(&mut self, page: usize, x: f32, y: f32, font: Font, size: f32, s: &str, ex: &Extra) -> Result<(), Error> {
        let tail: &[u8] = if ex.wraps() { b") Tj ET Q\n" } else { b") Tj ET\n" };
        use fmt::Write as _;
        let (pre, post) = self.mc_wrap(page);
        let mut head = std::mem::take(&mut self.scratch);
        head.clear();
        head.push_str(&pre);
        ex.open(&mut head);
        let _ = write!(head, "BT /{} {} Tf ", font.res(), size);
        if ex.tc != 0.0 {
            let _ = write!(head, "{:.3} Tc ", ex.tc);
        }
        if ex.space != 0.0 {
            let _ = write!(head, "{:.3} Tw ", ex.space);
        }
        let _ = write!(head, "{:.2} {:.2} Td (", x, y);
        if font.index() >= 4 {
            self.std_faces |= 1 << font.index();
        }
        // Exact output length, so the cap is checked before a byte is written.
        let body: usize = s
            .chars()
            .map(|ch| match winansi_code(ch) {
                b'(' | b')' | b'\\' => 2,
                0x80..=0xFF => 4,
                _ => 1,
            })
            .sum();
        let total = head.len() + body + tail.len() + post.len();
        if let Err(e) = self.room(total) {
            self.scratch = head;
            return Err(e);
        }
        if page + 1 < self.pages.len() {
            self.done_bytes += total;
        }
        let c = &mut self.pages[page].content;
        c.reserve(total);
        c.extend_from_slice(head.as_bytes());
        self.scratch = head;
        for ch in s.chars() {
            let b = winansi_code(ch);
            match b {
                b'(' | b')' | b'\\' => {
                    c.push(b'\\');
                    c.push(b);
                }
                0x80..=0xFF => c.extend_from_slice(format!("\\{:03o}", b).as_bytes()),
                _ => c.push(b),
            }
        }
        c.extend_from_slice(tail);
        c.extend_from_slice(post.as_bytes());
        Ok(())
    }

    /// Writes `s` in added font `i` as two-byte glyph ids (Identity-H) and records the glyphs it uses.
    fn put_custom(&mut self, page: usize, x: f32, y: f32, i: usize, size: f32, s: &str) -> Result<(), Error> {
        self.put_custom_ex(page, x, y, i, size, s, &Extra::NONE)
    }

    /// [`Layout::put_custom`] with a colour and letter spacing, and for `ex.space > 0` the words moved apart by that
    /// many points per space: a Type0 font ignores `Tw` (it applies to the one-byte code 32 only), so the line is
    /// shown with `TJ` and a number after each space glyph.
    #[allow(clippy::too_many_arguments)]
    fn put_custom_ex(&mut self, page: usize, x: f32, y: f32, i: usize, size: f32, s: &str, ex: &Extra) -> Result<(), Error> {
        let (pre, post) = self.mc_wrap(page);
        let mut head = pre;
        ex.open(&mut head);
        {
            use fmt::Write as _;
            let _ = write!(head, "BT /F{} {} Tf ", CUSTOM_FONT_FIRST + i, size);
            if ex.tc != 0.0 {
                let _ = write!(head, "{:.3} Tc ", ex.tc);
            }
            let _ = write!(head, "{:.2} {:.2} Td ", x, y);
        }
        // The number after a space glyph, in thousandths of the font size (positive moves the next glyph left).
        let (adj, spaces) = if ex.space > 0.0 { (format!("{:.3}", -ex.space * 1000.0 / size), s.chars().filter(|&c| c == ' ').count()) } else { (String::new(), 0) };
        let tj = spaces > 0;
        let tail: &[u8] = match (tj, ex.wraps()) {
            (false, false) => b"> Tj ET\n",
            (false, true) => b"> Tj ET Q\n",
            (true, false) => b">] TJ ET\n",
            (true, true) => b">] TJ ET Q\n",
        };
        head.push_str(if tj { "[<" } else { "<" });
        // Every character is four hex digits and every space of a TJ line adds its number and two delimiters, so the
        // output length is known before anything is written.
        let total = head.len() + 4 * s.chars().count() + spaces * (adj.len() + 2) + tail.len() + post.len();
        self.room(total)?;
        if page + 1 < self.pages.len() {
            self.done_bytes += total;
        }
        let c = &mut self.pages[page].content;
        c.reserve(total);
        c.extend_from_slice(head.as_bytes());
        let f = &mut self.fonts[i];
        for ch in s.chars() {
            let (gid, _) = f.glyphs.glyph(ch);
            if gid == 0 && (self.pdfa || self.ua) {
                // PDF/A-4 6.2.10.9: no text-showing operator may reference the .notdef glyph. PDF/UA needs the text
                // to map to Unicode, which glyph 0 does not.
                let std = if self.pdfa { "PDF/A" } else { "PDF/UA" };
                let m = format!("{} has the character U+{:04X}, which its font has no glyph for; {std} does not allow the .notdef glyph", self.at, ch as u32);
                return Err(if self.pdfa { Error::BadPdfa(m) } else { Error::BadPdfUa(m) });
            }
            f.gids.insert(gid);
            if gid != 0 {
                f.unicode.entry(gid).or_insert(ch);
            }
            for shift in [12u32, 8, 4, 0] {
                c.push(b"0123456789ABCDEF"[usize::from((gid >> shift) & 0xF)]);
            }
            if tj && ch == ' ' {
                c.push(b'>');
                c.extend_from_slice(adj.as_bytes());
                c.push(b'<');
            }
        }
        c.extend_from_slice(tail);
        c.extend_from_slice(post.as_bytes());
        Ok(())
    }

    /// Marks added font `i` as used, so it is written to the file and its size counted.
    fn use_font(&mut self, i: usize) {
        let f = &mut self.fonts[i];
        if !f.referenced {
            f.referenced = true;
            self.font_bytes += f.data.len();
        }
    }

    /// Lays out one text block. A `style` other than the default changes how each line is placed and drawn (see
    /// [`Layout::styled_line`]); the default style writes exactly the bytes a block always had.
    fn text(&mut self, text: &str, face: Face, size: f32, style: &TextStyle) -> Result<(), Error> {
        let styled = *style != TextStyle::default();
        let lh = size * style.leading();
        // Half the difference to the default line, so the glyphs stay centred in a taller or shorter line.
        let lead = (lh - size * LEADING) / 2.0;
        // More lines than the remaining pages can hold make `new_page` fail with `TooLarge`, so wrapping
        // further would only allocate lines that are never placed.
        let per_page = (self.page.text_h() / lh) as usize + 1;
        let max_lines = (self.limits.max_pages - self.pages.len() + 1) * per_page + 1;
        let max_w = self.page.text_w();
        let justify = style.align == Align::Justify;
        let mut ends = Vec::new();
        let ends_out = justify.then_some(&mut ends);
        let ls = style.letter_spacing;
        let lines = match face {
            Face::Std(font) => wrap_ex(text, size, ls, max_w, max_lines, |c| font.char_width(c), ends_out),
            Face::Custom(i) => {
                self.use_font(i);
                self.check_size()?;
                let g = &mut self.fonts[i].glyphs;
                // A zero advance still counts as 1/1000 em, so a font whose every advance is 0 cannot put a whole
                // paragraph on one line.
                wrap_ex(text, size, ls, max_w, max_lines, |c| g.glyph(c).1.max(1), ends_out)
            }
        };
        for (n, line) in lines.into_iter().enumerate() {
            if self.y - lh < self.page.margin_bottom && !self.at_top() {
                self.new_page()?;
            }
            let top = self.y;
            if self.marks_placed < self.marks.len() {
                self.place_marks(self.last(), top);
            }
            self.note_here(self.last(), top);
            self.y -= lh;
            let y = self.y + size * 0.2 + lead;
            if styled {
                self.styled_line(face, size, style, &line, justify && !ends[n], y, top)?;
                self.check_size()?;
                continue;
            }
            if !(self.ua && line.is_empty()) {
                match face {
                    Face::Std(font) => self.put_text(self.last(), self.page.margin_left, y, font, size, &line)?,
                    Face::Custom(i) => self.put_custom(self.last(), self.page.margin_left, y, i, size, &line)?,
                }
            }
            if self.active.is_some() || !self.active_annots.is_empty() {
                let w = match face {
                    Face::Std(font) => font.text_width(&line, size),
                    Face::Custom(i) => {
                        let g = &mut self.fonts[i].glyphs;
                        line.chars().map(|c| u64::from(g.glyph(c).1.max(1))).sum::<u64>() as f32 * size / 1000.0
                    }
                };
                if w > 0.0 {
                    self.quad(self.last(), self.page.margin_left, self.y, self.page.margin_left + w, top);
                }
            }
            self.check_size()?;
        }
        self.y -= size * 0.4; // paragraph gap
        Ok(())
    }

    /// Draws one line of a styled text block whose baseline is `y` and whose box spans `self.y` to `top`: places it by
    /// the alignment, and draws its colour, letter spacing, decorations, and the quad of a link or markup annotation
    /// at the place it ends up. `stretch` is set for a justified line that is not the last of its paragraph; one with
    /// no space stays where a left-aligned line is.
    #[allow(clippy::too_many_arguments)]
    fn styled_line(&mut self, face: Face, size: f32, st: &TextStyle, line: &str, stretch: bool, y: f32, top: f32) -> Result<(), Error> {
        if line.is_empty() {
            return Ok(());
        }
        let (mut units, mut chars, mut spaces) = (0u64, 0u64, 0u64);
        match face {
            Face::Std(font) => {
                for c in line.chars() {
                    units += u64::from(font.char_width(c));
                    chars += 1;
                    spaces += u64::from(c == ' ');
                }
            }
            Face::Custom(i) => {
                let g = &mut self.fonts[i].glyphs;
                for c in line.chars() {
                    units += u64::from(g.glyph(c).1.max(1));
                    chars += 1;
                    spaces += u64::from(c == ' ');
                }
            }
        }
        let w = units as f32 * size / 1000.0 + chars as f32 * st.letter_spacing;
        let (left, max_w) = (self.page.margin_left, self.page.text_w());
        let mut space = 0.0;
        let (x, drawn) = match st.align {
            Align::Left => (left, w),
            Align::Center => (left + ((max_w - w) / 2.0).max(0.0), w),
            Align::Right => (left + (max_w - w).max(0.0), w),
            Align::Justify if stretch && spaces > 0 && max_w > w => {
                space = (max_w - w) / spaces as f32;
                (left, max_w)
            }
            Align::Justify => (left, w),
        };
        let ex = Extra { rgb: (st.color != 0).then_some(st.color), tc: st.letter_spacing, space };
        let page = self.last();
        match face {
            Face::Std(font) => self.put_text_ex(page, x, y, font, size, line, &ex)?,
            Face::Custom(i) => self.put_custom_ex(page, x, y, i, size, line, &ex)?,
        }
        if (st.underline || st.strike) && drawn > 0.0 {
            // Thickness and offsets from the font size; each rule is centred on its offset.
            let t = (size * 0.05).max(0.5);
            let mut op = String::new();
            // Rules are artifacts, drawn after (and outside) the marked content of the text.
            if self.mc != Mc::Off {
                op.push_str("/Artifact BMC\n");
            }
            op.push_str("q ");
            if let Some(c) = ex.rgb {
                push_rg(&mut op, c);
            }
            use fmt::Write as _;
            for (on, centre) in [(st.underline, y - 0.12 * size), (st.strike, y + 0.28 * size)] {
                if on {
                    let _ = write!(op, "{x:.2} {:.2} {drawn:.2} {t:.2} re f ", centre - t / 2.0);
                }
            }
            op.push_str("Q\n");
            if self.mc != Mc::Off {
                op.push_str("EMC\n");
            }
            self.append(op.as_bytes())?;
        }
        if (self.active.is_some() || !self.active_annots.is_empty()) && w > 0.0 {
            self.quad(page, x, self.y, x + drawn, top);
        }
        Ok(())
    }

    /// Wraps the cells of `row` in `face` (a table cell is wrapped as text is) and returns the lines and height.
    fn layout_row(&mut self, row: &[String], t: &Table, face: Face) -> (RowLines, f32) {
        let max_h = self.page.text_h();
        match face {
            Face::Std(font) => layout_cells(row, t, max_h, |c| font.char_width(c)),
            // A zero advance still counts as 1/1000 em, as in `text`.
            Face::Custom(i) => {
                let g = &mut self.fonts[i].glyphs;
                layout_cells(row, t, max_h, |c| g.glyph(c).1.max(1))
            }
        }
    }

    /// Lays out a table. `custom` is the index of an added font for the header and the body ([`Block::FontTable`]);
    /// `None` sets the header in Helvetica-Bold and the body in Helvetica.
    fn table(&mut self, t: &Table, custom: Option<usize>) -> Result<(), Error> {
        let ncols = t.column_widths.len();
        if ncols == 0 {
            return Err(Error::BadTable("no columns".into()));
        }
        let too_wide = |r: &Vec<String>| r.len() > ncols;
        if t.header.iter().any(too_wide) || t.rows.iter().any(too_wide) {
            return Err(Error::BadTable("row has more cells than columns".into()));
        }
        let (head_face, body_face) = match custom {
            Some(i) => {
                self.use_font(i);
                self.check_size()?;
                (Face::Custom(i), Face::Custom(i))
            }
            None => (Face::Std(Font::HelveticaBold), Face::Std(Font::Helvetica)),
        };
        let size = t.font_size;
        let max_row_h = self.page.text_h();

        let header = t.header.as_ref().map(|h| self.layout_row(h, t, head_face));
        let header_h = header.as_ref().map_or(0.0, |(_, h)| *h);
        if header_h > max_row_h {
            return Err(Error::RowTooTall);
        }
        // Rows are laid out one at a time, as they are drawn, so a table whose rows are too tall stops early.
        let mut rows = t.rows.iter();
        let mut first = None;
        if let Some((cells, h)) = &header {
            // The header goes with the first row: drawn alone at the bottom of a page it would be repeated
            // above that row on the next one. A pair that cannot fit even a fresh page is rejected in the
            // row loop below, so it is not worth a new page here.
            first = rows.next().map(|r| self.layout_row(r, t, body_face));
            let first_h = first.as_ref().map_or(0.0, |(_, rh)| *rh);
            // Subtract in the order the row loop below does, `(y - header) - row`: float32 rounds `y - (header +
            // row)` differently when the pair fills the space exactly, and the header would be drawn anyway.
            if self.y - h - first_h < self.page.margin_bottom && !self.at_top() && h + first_h <= max_row_h {
                self.new_page()?;
            }
            self.draw_row(cells, head_face, size, *h, &t.column_widths, true, false)?;
        }
        while let Some((cells, h)) = first.take().or_else(|| rows.next().map(|r| self.layout_row(r, t, body_face))) {
            // A row that cannot fit under the header repeated on a fresh page can never be placed.
            if header_h + h > max_row_h {
                return Err(Error::RowTooTall);
            }
            if self.y - h < self.page.margin_bottom && !self.at_top() {
                self.new_page()?;
                if let Some((hc, hh)) = &header {
                    self.draw_row(hc, head_face, size, *hh, &t.column_widths, true, true)?;
                }
            }
            self.draw_row(&cells, body_face, size, h, &t.column_widths, false, false)?;
        }
        self.y -= size * 0.6;
        Ok(())
    }

    /// Draws one row. `shade` marks a header row (grey cells, `TH` cells); `repeat` is a header row drawn again
    /// at the top of a later page. In PDF/UA mode the shading and borders are artifacts, a row is a `TR` and a
    /// cell a `TH` or `TD` holding one marked-content sequence per non-empty line, and a repeated header row is
    /// an artifact altogether.
    #[allow(clippy::too_many_arguments)]
    fn draw_row(&mut self, cells: &RowLines, face: Face, size: f32, h: f32, widths: &[f32], shade: bool, repeat: bool) -> Result<(), Error> {
        let top = self.y;
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), top);
        }
        let lh = size * LEADING;
        let table = self.parent;
        let row = (self.ua && !repeat).then(|| self.push_rec(Sk::Tr, table, NONE, 0));
        use fmt::Write as _;
        let mut op = String::new();
        // The same for every cell of the row, formatted once.
        let (bottom, height) = (format!("{:.2}", top - h), format!("{h:.2}"));
        let (mut last_w, mut width) = (f32::NAN, String::new());
        let mut x = self.page.margin_left;
        for i in 0..cells.ends.len() {
            let (lines, w) = (cells.cell(i), widths[i]);
            if w != last_w {
                last_w = w;
                width.clear();
                let _ = write!(width, "{w:.2}");
            }
            if let Some(tr) = row {
                let (kind, tag) = if shade { (Sk::Th, "TH") } else { (Sk::Td, "TD") };
                self.parent = self.push_rec(kind, tr, NONE, 0);
                self.mc = Mc::Content(tag);
            } else if self.ua {
                self.mc = Mc::Artifact;
            }
            op.clear();
            if self.ua {
                op.push_str("/Artifact BMC\n");
            }
            if shade {
                let _ = writeln!(op, "0.9 g {x:.2} {bottom} {width} {height} re f 0 g");
            }
            let _ = writeln!(op, "0.5 w {x:.2} {bottom} {width} {height} re S");
            if self.ua {
                op.push_str("EMC\n");
            }
            self.append(op.as_bytes())?;
            for (n, line) in lines.iter().enumerate() {
                if self.ua && line.is_empty() {
                    continue;
                }
                let y = top - CELL_PAD - (n as f32 + 1.0) * lh + size * 0.2 + (lh - size) / 2.0;
                match face {
                    Face::Std(font) => self.put_text(self.last(), x + CELL_PAD, y, font, size, line)?,
                    Face::Custom(i) => self.put_custom(self.last(), x + CELL_PAD, y, i, size, line)?,
                }
                // Checked per line: a cell holds up to hundreds of lines of ~0.5 MB each, and the cap must stop
                // the writing before the whole cell is in memory.
                self.check_size()?;
            }
            x += w;
        }
        self.parent = table;
        self.mc = Mc::Off;
        self.y = top - h;
        if self.ua {
            self.check_size()?;
        }
        Ok(())
    }

    fn image(&mut self, img: &'a Image, width: f32) -> Result<(), Error> {
        let max_h = self.page.text_h();
        let max_w = self.page.text_w();
        let mut w = width.min(max_w);
        let mut h = w * img.height as f32 / img.width as f32;
        if h > max_h {
            h = max_h;
            w = h * img.width as f32 / img.height as f32;
        }
        if !(w > 0.0 && h > 0.0) {
            return Err(Error::BadDimension(format!("image renders with a zero-sized side ({w} x {h})")));
        }
        if self.y - h < self.page.margin_bottom && !self.at_top() {
            self.new_page()?;
        }
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), self.y);
        }
        self.note_here(self.last(), self.y);
        // Every block owns its own `Image`, so a pointer-identity lookup never hits: one XObject per block.
        self.images.push(img);
        self.image_bytes += img.data_len();
        let idx = self.images.len() - 1;
        let y = self.y - h;
        self.cur().images.push(idx);
        // Two decimals, except for a side under 0.01 pt: `{:.2}` would print 0.00, a singular matrix.
        let side = |v: f32| if v >= 0.01 { format!("{v:.2}") } else { format!("{v}") };
        let (pre, post) = self.mc_wrap(self.last());
        let op = format!("{pre}q {} 0 0 {} {:.2} {:.2} cm /Im{} Do Q\n{post}", side(w), side(h), self.page.margin_left, y, idx + 1);
        self.append(op.as_bytes())?;
        self.quad(self.last(), self.page.margin_left, y, self.page.margin_left + w, y + h);
        self.y = y - 8.0;
        self.check_size()
    }

    /// Lays out an SVG like an image: at the left margin, scaled down to fit the text area, on a new page when it
    /// does not fit, with 8 pt below it. The box, then each element, is appended through `append`, so the content
    /// cap holds and is checked per element.
    fn svg(&mut self, svg: &Svg, width: f32) -> Result<(), Error> {
        let max_h = f64::from(self.page.text_h());
        let max_w = f64::from(self.page.text_w());
        let (sw, sh) = svg.size();
        let mut w = f64::from(width).min(max_w);
        let mut h = w * sh / sw;
        if h > max_h {
            h = max_h;
            w = h * sw / sh;
        }
        let (w, h) = (w as f32, h as f32);
        if !(w > 0.0 && h > 0.0) {
            return Err(Error::BadDimension(format!("svg renders with a zero-sized side ({w} x {h})")));
        }
        if self.y - h < self.page.margin_bottom && !self.at_top() {
            self.new_page()?;
        }
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), self.y);
        }
        self.note_here(self.last(), self.y);
        let y = self.y - h;
        let (open, boxm) = svg.open(f64::from(self.page.margin_left), f64::from(y), f64::from(w), f64::from(h)).map_err(Error::BadSvg)?;
        let (pre, post) = self.mc_wrap(self.last());
        if !pre.is_empty() {
            self.append(pre.as_bytes())?;
        }
        self.append(open.as_bytes())?;
        self.std_faces |= svg.text_faces();
        let mut buf = String::new();
        // `emit` calls for an opacity state, a pattern and each element's bytes in turn, never together.
        let this = std::cell::RefCell::new(&mut *self);
        svg.emit(
            &boxm,
            &mut buf,
            &mut |fill, stroke| this.borrow_mut().gs_index(fill, stroke),
            &mut |body| this.borrow_mut().pat_index(body),
            |s| this.borrow_mut().append(s.as_bytes()),
        )?;
        self.append(b"Q\n")?;
        if !post.is_empty() {
            self.append(post.as_bytes())?;
        }
        self.quad(self.last(), self.page.margin_left, y, self.page.margin_left + w, y + h);
        self.y = y - 8.0;
        self.check_size()
    }

    /// The number minus one of the `ExtGState` for a (fill, stroke) opacity pair, adding it on first use, and
    /// records that the current page uses it.
    fn gs_index(&mut self, fill: u16, stroke: u16) -> Result<usize, Error> {
        let k = match self.gs.iter().position(|p| *p == (fill, stroke)) {
            Some(k) => k,
            None => {
                if self.gs.len() >= MAX_EXTGSTATES {
                    return Err(Error::TooLarge(format!("more than {MAX_EXTGSTATES} distinct pairs of fill and stroke opacity")));
                }
                self.gs.push((fill, stroke));
                self.nav_bytes += 64;
                self.check_size()?;
                self.gs.len() - 1
            }
        };
        let page = self.cur();
        if !page.gs.contains(&k) {
            page.gs.push(k);
        }
        Ok(k)
    }

    /// The number minus one of the pattern with this dictionary, adding it on first use (identical dictionaries
    /// are one object), and records that the current page uses it. The dictionary's bytes count against the cap.
    fn pat_index(&mut self, body: &str) -> Result<usize, Error> {
        use std::hash::{Hash, Hasher};
        // Found by hash and compared, so a dictionary is held once: a large gradient costs its bytes one time.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        body.hash(&mut hasher);
        let key = hasher.finish();
        let found = self.pat_map.get(&key).and_then(|ks| ks.iter().copied().find(|&k| self.pats[k] == body));
        let k = match found {
            Some(k) => k,
            None => {
                if self.pats.len() >= MAX_PATTERNS {
                    return Err(Error::TooLarge(format!("more than {MAX_PATTERNS} distinct gradient patterns")));
                }
                let k = self.pats.len();
                self.nav_bytes += body.len() + 32;
                self.pats.push(body.to_string());
                self.pat_map.entry(key).or_default().push(k);
                self.check_size()?;
                k
            }
        };
        let page = self.cur();
        if !page.pats.contains(&k) {
            page.pats.push(k);
        }
        Ok(k)
    }

    /// Draws the headers and footers on every page (the only place that does), after the last block. `faces`
    /// are the header and footer fonts. Appends go through `room`, so the content cap holds.
    fn decorate(&mut self, hf: &HeaderFooter, faces: [Face; 2]) -> Result<(), Error> {
        let pages = self.pages.len();
        let last_no = u64::from(hf.first_page_number) + pages as u64 - 1;
        let text_w = self.page.text_w();
        let bands = [("header", &hf.header, faces[0], self.page.height - BAND_OFFSET), ("footer", &hf.footer, faces[1], BAND_OFFSET)];
        let parsed = bands.map(|(_, b, _, _)| {
            b.slots().map(|s| s.as_deref().map(|t| parse_template(t).expect("slot text is checked by set_header_footer")))
        });
        // A font is marked used only if some page is drawn: with one page and `skip_first_page` nothing is.
        if (hf.skip_first_page as usize) < pages {
            for (_, b, face, _) in &bands {
                if let (true, Face::Custom(i)) = (b.has_text(), face) {
                    self.use_font(*i);
                }
            }
        }
        self.check_size()?;
        for page in hf.skip_first_page as usize..pages {
            let no = u64::from(hf.first_page_number) + page as u64;
            for ((name, band, face, y), slots) in bands.iter().zip(&parsed) {
                if self.pdfa || self.ua {
                    self.at = format!("the {name} band");
                }
                // (x, width, text) of each present slot, left to right.
                let mut placed: Vec<(f32, f32, String)> = Vec::with_capacity(3);
                for (k, parts) in slots.iter().enumerate() {
                    let Some(parts) = parts else { continue };
                    let s = expand_template(parts, no, last_no);
                    let w = match *face {
                        Face::Std(f) => f.text_width(&s, band.size),
                        Face::Custom(i) => {
                            let g = &mut self.fonts[i].glyphs;
                            s.chars().map(|c| u64::from(g.glyph(c).1.max(1))).sum::<u64>() as f32 * band.size / 1000.0
                        }
                    };
                    if w > text_w {
                        return Err(Error::BadDimension(format!(
                            "{name} text on page {} is {w} pt wide, more than the {text_w} pt text width",
                            page + 1
                        )));
                    }
                    let x = match k {
                        0 => self.page.margin_left,
                        1 => self.page.margin_left + text_w / 2.0 - w / 2.0,
                        _ => self.page.width - self.page.margin_right - w,
                    };
                    placed.push((x, w, s));
                }
                if placed.windows(2).any(|p| p[1].0 < p[0].0 + p[0].1) {
                    return Err(Error::BadDimension(format!("{name} texts overlap on page {}", page + 1)));
                }
                self.mc = match (self.ua, *name) {
                    (false, _) => Mc::Off,
                    (true, "header") => Mc::Header,
                    (true, _) => Mc::Footer,
                };
                for (x, _, s) in &placed {
                    match *face {
                        Face::Std(f) => self.put_text(page, *x, *y, f, band.size, s)?,
                        Face::Custom(i) => self.put_custom(page, *x, *y, i, band.size, s)?,
                    }
                    self.check_size()?;
                }
                self.mc = Mc::Off;
            }
        }
        Ok(())
    }

    fn finish(mut self, crypt: Option<Crypt<'_>>) -> Result<Vec<u8>, Error> {
        // Object ids: 1 catalog, 2 pages, 3..=6 fonts, 7..=10 font descriptors (PDF/A mode writes none of
        // these four faces and starts the images at 3), then images, then five objects per added font that text
        // used (Type0, CIDFont, descriptor, FontFile2, ToUnicode), then two (font, descriptor) per further built-in
        // face that text used, then (content, page) pairs.
        let nobuiltin = self.pdfa || self.ua;
        let first_image = if nobuiltin { 3usize } else { 11 };
        // An image with an alpha plane takes a second object, its soft mask, right after it.
        let image_ids: Vec<usize> = self
            .images
            .iter()
            .scan(first_image, |next, img| {
                let id = *next;
                *next += 1 + img.alpha.is_some() as usize;
                Some(id)
            })
            .collect();
        let first_font = first_image + self.images.iter().map(|i| 1 + i.alpha.is_some() as usize).sum::<usize>();
        let used_custom = self.fonts.iter().filter(|f| f.referenced).count();
        let face_first = first_font + 5 * used_custom;
        // The eight faces beyond the first four are written only when used (never in PDF/A or PDF/UA mode, which
        // refuse the text that would use them), so a document that uses none has the ids it always had.
        let more_faces: Vec<Font> = if nobuiltin { Vec::new() } else { Font::ALL[4..].iter().copied().filter(|f| self.std_faces >> f.index() & 1 == 1).collect() };
        let first_page = face_first + 2 * more_faces.len();
        let mut w = Writer::new(crypt);

        let next_id = first_page + 2 * self.pages.len();
        let has_dates = !self.pdfa && self.metadata.is_some_and(|m| m.created.is_some() || m.modified.is_some());
        let info_id = has_dates.then_some(next_id);
        let xmp_id = self.metadata.map(|_| next_id + has_dates as usize);
        let mut catalog = String::from("<< /Type /Catalog /Pages 2 0 R");
        if let (Some(m), Some(id)) = (self.metadata, xmp_id) {
            catalog.push_str(&format!(" /Metadata {id} 0 R"));
            if let Some(l) = &m.language {
                catalog.push_str(&format!(" /Lang {}", pdf_text_string(l)));
            }
        }
        // Annotations, then the outline root and its items, are numbered after the XMP stream.
        let nav_first = next_id + has_dates as usize + self.metadata.is_some() as usize;
        let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
        for (k, q) in self.quads.iter().enumerate() {
            match groups.last_mut() {
                Some(g) if self.quads[g.start].link == q.link && self.quads[g.start].page == q.page => g.end = k + 1,
                _ => groups.push(k..k + 1),
            }
        }
        let mut page_annots: Vec<String> = Vec::new();
        if !groups.is_empty() {
            page_annots.resize(self.pages.len(), String::new());
            for (k, g) in groups.iter().enumerate() {
                page_annots[self.quads[g.start].page].push_str(&format!("{} 0 R ", nav_first + k));
            }
        }
        // PDF/UA mode: each link annotation is also an object reference in the `Link` element of its block.
        let mut recs = std::mem::take(&mut self.recs);
        let mut annot_keys: Vec<(usize, u32)> = Vec::new();
        if self.ua {
            for (k, g) in groups.iter().enumerate() {
                let q = &self.quads[g.start];
                let link = self.link_recs[q.link];
                debug_assert!(link != tagged::NONE, "a linked block that drew an annotation has a Link element");
                recs.push(tagged::Rec { kind: tagged::Sk::Objr, parent: link, page: q.page as u32, aux: (nav_first + k) as u32 });
                annot_keys.push((self.pages.len() + k, link));
            }
        }
        let bookmarks: Vec<(&str, (usize, f32, u32), u8)> = self
            .marks
            .iter()
            .filter_map(|m| match m.kind {
                MarkKind::Bookmark { title, level } => Some((title, m.place, level)),
                MarkKind::Anchor(_) => None,
            })
            .collect();
        let outline_root = nav_first + groups.len();
        if !bookmarks.is_empty() {
            catalog.push_str(&format!(" /Outlines {outline_root} 0 R /PageMode /UseOutlines"));
        }
        // The ExtGState objects of SVG opacity follow the outline items, so no other id moves.
        let first_gs = outline_root + if bookmarks.is_empty() { 0 } else { 1 + bookmarks.len() };
        // PDF/A mode: the output intent and its sRGB profile are the last two objects.
        let first_pat = first_gs + self.gs.len();
        let intent = self.pdfa.then(|| first_pat + self.pats.len());
        if let Some(id) = intent {
            catalog.push_str(&format!(" /OutputIntents [{id} 0 R]"));
        }
        let link_flags = if self.pdfa || self.ua { " /F 4" } else { "" };
        let builtin: &[Font] = if nobuiltin { &[] } else { &Font::ALL[..4] };
        // PDF/UA mode: the structure tree objects are the last ones, after the output intent (two objects in
        // PDF/A mode), so no id of a document without PDF/UA moves.
        let ua_first = first_pat + self.pats.len() + if self.pdfa { 2 } else { 0 };
        if self.ua {
            catalog.push_str(&format!(" /MarkInfo << /Marked true >> /StructTreeRoot {ua_first} 0 R /ViewerPreferences << /DisplayDocTitle true >>"));
        }
        // Annotations and fields are numbered after everything else, the structure tree included.
        let n_elems = recs.iter().filter(|r| r.kind.is_elem()).count();
        let extra_first = ua_first + if self.ua { 3 + n_elems } else { 0 };
        let ex = self.plan_extras(extra_first, !nobuiltin, &mut recs, &mut annot_keys, self.pages.len() + groups.len());
        if let Some(id) = ex.acroform() {
            catalog.push_str(&format!(" /AcroForm {id} 0 R"));
        }
        if !ex.page_objs.is_empty() && page_annots.is_empty() {
            page_annots.resize(self.pages.len(), String::new());
        }
        for &(page, id) in &ex.page_objs {
            page_annots[page].push_str(&format!("{id} 0 R "));
        }
        let ids = if self.ua { tagged::element_ids(&recs, ua_first) } else { Vec::new() };
        catalog.push_str(" >>");
        w.obj(1, catalog.into_bytes());
        let kids: String = (0..self.pages.len()).map(|i| format!("{} 0 R ", first_page + 2 * i + 1)).collect();
        w.obj(2, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, self.pages.len()).into_bytes());
        for &f in builtin {
            write_builtin_font(&mut w, f, 3 + f.index(), 7 + f.index());
        }
        for (img, &id) in self.images.iter().zip(&image_ids) {
            let (cs, filter, data) = match &img.data {
                ImageData::Rgb(d) => ("DeviceRGB", "FlateDecode", deflate(d)),
                ImageData::Gray(d) => ("DeviceGray", "FlateDecode", deflate(d)),
                ImageData::Jpeg { bytes, components } => (
                    if *components == 1 { "DeviceGray" } else { "DeviceRGB" },
                    "DCTDecode",
                    bytes.clone(),
                ),
            };
            let smask = if img.alpha.is_some() { format!(" /SMask {} 0 R", id + 1) } else { String::new() };
            let dict = format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{} /BitsPerComponent 8 /Filter /{} /Length {}{} >>",
                img.width, img.height, cs, filter, data.len(), smask
            );
            w.stream(id, dict, data);
            if let Some(a) = &img.alpha {
                let data = deflate(a);
                let dict = format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>",
                    img.width, img.height, data.len()
                );
                w.stream(id + 1, dict, data);
            }
        }
        let mut fonts: String = builtin.iter().map(|f| format!("/{} {} 0 R ", f.res(), 3 + f.index())).collect();
        for (k, &f) in more_faces.iter().enumerate() {
            let id = face_first + 2 * k;
            write_builtin_font(&mut w, f, id, id + 1);
            fonts.push_str(&format!("/{} {} 0 R ", f.res(), id));
        }
        // Subsets are charged against the cap too: hinting tables and glyph data are copied from the file, and a
        // font may be built so that several directory entries claim the same bytes.
        let mut subset_bytes = 0usize;
        for (n, (i, f)) in self.fonts.iter().enumerate().filter(|(_, f)| f.referenced).enumerate() {
            let (type0, cid_font, desc, file, to_uni) = (first_font + 5 * n, first_font + 5 * n + 1, first_font + 5 * n + 2, first_font + 5 * n + 3, first_font + 5 * n + 4);
            let subset = truetype::subset(f.data, &f.gids)?;
            subset_bytes = subset_bytes.saturating_add(subset.len());
            if subset_bytes > self.limits.max_content_bytes {
                return Err(Error::TooLarge(format!("embedded font data exceeds {} bytes", self.limits.max_content_bytes)));
            }
            let name = format!("{}+{}", truetype::subset_tag(f.data, &f.gids), f.info.ps_name);
            let mut gids = f.gids.clone();
            gids.insert(0);
            let widths: String = gids.iter().map(|&g| format!("{g} [{}] ", f.glyphs.advance(g))).collect();
            w.obj(
                type0,
                format!("<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid_font} 0 R] /ToUnicode {to_uni} 0 R >>").into_bytes(),
            );
            w.obj(
                cid_font,
                format!(
                    "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc} 0 R /CIDToGIDMap /Identity /DW 1000 /W [{widths}] >>"
                )
                .into_bytes(),
            );
            let m = f.info;
            w.obj(
                desc,
                format!(
                    "<< /Type /FontDescriptor /FontName /{name} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontFile2 {file} 0 R >>",
                    m.flags, m.bbox[0], m.bbox[1], m.bbox[2], m.bbox[3], m.italic_angle, m.ascent, m.descent, m.cap_height, m.stem_v
                )
                .into_bytes(),
            );
            let data = deflate(&subset);
            w.stream(file, format!("<< /Filter /FlateDecode /Length {} /Length1 {} >>", data.len(), subset.len()), data);
            let cmap = deflate(&truetype::to_unicode_cmap(&f.unicode));
            w.stream(to_uni, format!("<< /Filter /FlateDecode /Length {} >>", cmap.len()), cmap);
            fonts.push_str(&format!("/F{} {} 0 R ", CUSTOM_FONT_FIRST + i, type0));
        }
        // `fonts` above lists the built-in faces and every added font used.
        for (i, p) in self.pages.iter().enumerate() {
            let cid = first_page + 2 * i;
            let data = deflate(&p.content);
            w.stream(cid, format!("<< /Filter /FlateDecode /Length {} >>", data.len()), data);
            let xo: String = p.images.iter().map(|&k| format!("/Im{} {} 0 R ", k + 1, image_ids[k])).collect();
            let gsres = if p.gs.is_empty() {
                String::new()
            } else {
                let mut used = p.gs.clone();
                used.sort_unstable();
                let list: String = used.iter().map(|&k| format!("/GS{} {} 0 R ", k + 1, first_gs + k)).collect();
                format!(" /ExtGState << {list}>>")
            };
            let patres = if p.pats.is_empty() {
                String::new()
            } else {
                let mut used = p.pats.clone();
                used.sort_unstable();
                let list: String = used.iter().map(|&k| format!("/P{} {} 0 R ", k + 1, first_pat + k)).collect();
                format!(" /Pattern << {list}>>")
            };
            let annots = match page_annots.get(i) {
                Some(s) if !s.is_empty() => format!(" /Annots [{}]", s.trim_end()),
                _ => String::new(),
            };
            let ua_page = if self.ua { format!(" /StructParents {i} /Tabs /S") } else { String::new() };
            w.obj(
                cid + 1,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R /Resources << /Font << {}>> /XObject << {}>>{}{} >>{}{} >>",
                    self.page.width, self.page.height, cid, fonts, xo, gsres, patres, annots, ua_page
                )
                .into_bytes(),
            );
        }
        if let (Some(m), Some(xmp_id)) = (self.metadata, xmp_id) {
            if let Some(id) = info_id {
                let mut info = String::from("<<");
                if let Some(t) = &m.created {
                    info.push_str(&format!(" /CreationDate ({})", t.to_pdf()));
                }
                if let Some(t) = &m.modified {
                    info.push_str(&format!(" /ModDate ({})", t.to_pdf()));
                }
                info.push_str(" >>");
                w.obj(id, info.into_bytes());
            }
            let xmp = m.xmp(self.pdfa, self.ua).into_bytes();
            w.stream(xmp_id, format!("<< /Type /Metadata /Subtype /XML /Length {} >>", xmp.len()), xmp);
        }
        // A destination is a page position. In PDF/UA mode it is a GoTo action: `/D` is the page destination, so
        // viewers navigate, and `/SD` the structure destination (ISO 14289-2 8.8), the element of the block at
        // that place with the same position. The key is `/Dest` or `/A` accordingly.
        let dest = |(page, y, elem): (usize, f32, u32)| {
            let d = format!("[{} 0 R /XYZ 0 {:.2} null]", first_page + 2 * page + 1, y);
            if self.ua {
                format!("/A << /S /GoTo /D {d} /SD [{} 0 R /XYZ 0 {:.2} null] >>", ids[elem as usize], y)
            } else {
                format!("/Dest {d}")
            }
        };
        if !groups.is_empty() {
            let anchors: BTreeMap<&str, (usize, f32, u32)> = self
                .marks
                .iter()
                .filter_map(|m| match m.kind {
                    MarkKind::Anchor(n) => Some((n, m.place)),
                    MarkKind::Bookmark { .. } => None,
                })
                .collect();
            for (k, g) in groups.iter().enumerate() {
                let qs = &self.quads[g.clone()];
                let (x0, y0, x1, y1) = qs.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, q| (a.0.min(q.x0), a.1.min(q.y0), a.2.max(q.x1), a.3.max(q.y1)));
                let points: String = qs
                    .iter()
                    .map(|q| format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} ", q.x0, q.y1, q.x1, q.y1, q.x0, q.y0, q.x1, q.y0))
                    .collect();
                let target = match self.links[qs[0].link] {
                    Link::Uri(u) => format!("/A << /S /URI /URI {} >>", pdf_text_string(u)),
                    Link::Anchor(n) => dest(anchors[n.as_str()]),
                };
                let ua_annot = if self.ua { format!(" /Contents {} /StructParent {}", self.link_contents[qs[0].link], self.pages.len() + k) } else { String::new() };
                w.obj(
                    nav_first + k,
                    format!(
                        "<< /Type /Annot /Subtype /Link /Rect [{x0:.2} {y0:.2} {x1:.2} {y1:.2}] /QuadPoints [{}] /Border [0 0 0]{link_flags}{ua_annot} {target} >>",
                        points.trim_end()
                    )
                    .into_bytes(),
                );
            }
        }
        if !bookmarks.is_empty() {
            // Every item with children is open, so an item's /Count is its number of descendants.
            #[derive(Clone, Default)]
            struct Node {
                parent: Option<usize>,
                first: Option<usize>,
                last: Option<usize>,
                prev: Option<usize>,
                next: Option<usize>,
                count: usize,
            }
            let mut nodes = vec![Node::default(); bookmarks.len()];
            let (mut root_first, mut root_last) = (None, None);
            let mut stack: Vec<usize> = Vec::new();
            for (i, (_, _, level)) in bookmarks.iter().enumerate() {
                // `check_nav` made every level at most one deeper than the one before, so the stack is deep enough.
                stack.truncate(usize::from(*level) - 1);
                for &a in &stack {
                    nodes[a].count += 1;
                }
                let parent = stack.last().copied();
                let prev = match parent {
                    Some(p) => nodes[p].last,
                    None => root_last,
                };
                nodes[i].parent = parent;
                nodes[i].prev = prev;
                if let Some(pv) = prev {
                    nodes[pv].next = Some(i);
                }
                match parent {
                    Some(p) => {
                        nodes[p].first.get_or_insert(i);
                        nodes[p].last = Some(i);
                    }
                    None => {
                        root_first.get_or_insert(i);
                        root_last = Some(i);
                    }
                }
                stack.push(i);
            }
            let id = |j: usize| outline_root + 1 + j;
            w.obj(
                outline_root,
                format!(
                    "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
                    id(root_first.unwrap()),
                    id(root_last.unwrap()),
                    bookmarks.len()
                )
                .into_bytes(),
            );
            for (i, (title, place, _)) in bookmarks.iter().enumerate() {
                let n = &nodes[i];
                let mut d = format!("<< /Title {} /Parent {} 0 R", pdf_text_string(title), n.parent.map_or(outline_root, id));
                for (key, v) in [("Prev", n.prev), ("Next", n.next)] {
                    if let Some(j) = v {
                        d.push_str(&format!(" /{key} {} 0 R", id(j)));
                    }
                }
                if let (Some(f), Some(l)) = (n.first, n.last) {
                    d.push_str(&format!(" /First {} 0 R /Last {} 0 R /Count {}", id(f), id(l), n.count));
                }
                d.push_str(&format!(" {} >>", dest(*place)));
                w.obj(id(i), d.into_bytes());
            }
        }
        for (k, &(fill, stroke)) in self.gs.iter().enumerate() {
            w.obj(first_gs + k, format!("<< /Type /ExtGState /ca {} /CA {} >>", svg::opacity(fill), svg::opacity(stroke)).into_bytes());
        }
        for (k, body) in self.pats.iter().enumerate() {
            w.obj(first_pat + k, body.clone().into_bytes());
        }
        if let Some(id) = intent {
            w.obj(
                id,
                format!("<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) /Info (sRGB IEC61966-2.1) /DestOutputProfile {} 0 R >>", id + 1).into_bytes(),
            );
            let profile = icc::srgb_profile();
            w.stream(id + 1, format!("<< /N 3 /Length {} >>", profile.len()), profile);
        }
        if self.ua {
            let mcids: Vec<u32> = self.pages.iter().map(|p| p.mcid).collect();
            tagged::write(
                &mut w,
                &tagged::Input {
                    recs: &recs,
                    ids: &ids,
                    alts: &self.alts,
                    mcids: &mcids,
                    root: ua_first,
                    first_page,
                    annots: &annot_keys,
                    next_key: ex.next_key,
                },
            );
        }
        self.write_extras(&mut w, &ex, first_page);
        w.finish(info_id)
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

/// [`deflate`] for many small streams, with the same bytes out. One compressor is reset between streams in place
/// of a new one per stream (its ~300 KB of tables are allocated and cleared on every `compress_to_vec_zlib`), and
/// a stream equal to one compressed before is not compressed again: the appearance streams of a thousand fields
/// of one size are the same few streams. Compressing even 100 bytes costs about 12 us.
#[derive(Default)]
struct Deflater {
    compressor: Option<Box<miniz_oxide::deflate::core::CompressorOxide>>,
    /// Compressed small streams by content. Bounded, so a document of distinct streams does not grow it.
    seen: std::collections::HashMap<Box<[u8]>, Vec<u8>>,
}

impl Deflater {
    /// Streams longer than this are not remembered.
    const MAX_KEY: usize = 1024;
    /// Most streams remembered.
    const MAX_SEEN: usize = 256;

    fn deflate(&mut self, data: &[u8]) -> Vec<u8> {
        if data.len() > Self::MAX_KEY {
            return self.compress(data);
        }
        if let Some(z) = self.seen.get(data) {
            return z.clone();
        }
        let z = self.compress(data);
        if self.seen.len() < Self::MAX_SEEN {
            self.seen.insert(data.into(), z.clone());
        }
        z
    }

    fn compress(&mut self, mut data: &[u8]) -> Vec<u8> {
        use miniz_oxide::deflate::core::{compress, create_comp_flags_from_zip_params, CompressorOxide, TDEFLFlush, TDEFLStatus};
        let c = match &mut self.compressor {
            Some(c) => {
                c.reset();
                c
            }
            // Level 6, a zlib header and the default strategy, as `compress_to_vec_zlib(data, 6)`.
            None => self.compressor.insert(Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(6, 15, 0)))),
        };
        let mut out = vec![0; (data.len() / 2).max(2)];
        let mut at = 0;
        loop {
            let (status, read, wrote) = compress(c, data, &mut out[at..], TDEFLFlush::Finish);
            at += wrote;
            match status {
                TDEFLStatus::Done => {
                    out.truncate(at);
                    return out;
                }
                TDEFLStatus::Okay => {
                    data = &data[read..];
                    if out.len() - at < 30 {
                        out.resize(out.len() * 2, 0);
                    }
                }
                _ => unreachable!("miniz_oxide failed to compress a slice into a growable buffer"),
            }
        }
    }
}

/// Writes the built-in face `f` as object `id` with its descriptor `desc`.
fn write_builtin_font(w: &mut Writer, f: Font, id: usize, desc: usize) {
    let m = f.metrics();
    // ISO 32000-2 Table 109: FontDescriptor is required, also for the
    // standard 14 fonts. FirstChar/LastChar/Widths cover WinAnsi 32..=255;
    // codes this crate never emits (127..=159) have width 0.
    let widths: String = m.widths[32..=255].iter().map(|w| format!("{w} ")).collect();
    w.obj(
        id,
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 255 /Widths [{}] /FontDescriptor {} 0 R >>",
            f.base_name(),
            widths,
            desc
        )
        .into_bytes(),
    );
    // Nonsymbolic (32), plus FixedPitch (1) for Courier, Serif (2) for Times and Italic (64) for a slanted face.
    let fixed = matches!(f, Font::Courier | Font::CourierBold | Font::CourierOblique | Font::CourierBoldOblique);
    let serif = matches!(f, Font::TimesRoman | Font::TimesBold | Font::TimesItalic | Font::TimesBoldItalic);
    let flags = 32 + u32::from(fixed) + 2 * u32::from(serif) + 64 * u32::from(m.italic_angle != 0.0);
    w.obj(
        desc,
        format!(
            "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /MissingWidth 0 >>",
            f.base_name(), flags, m.bbox[0], m.bbox[1], m.bbox[2], m.bbox[3],
            m.italic_angle, m.ascent, m.descent, m.cap_height, m.stem_v
        )
        .into_bytes(),
    );
}

/// Greedy word wrap; hard-breaks words wider than `max_w`. Returns between 1 and `max_lines` lines
/// (`max_lines` must be at least 1). Once that many lines exist the rest of `text` is not wrapped, so the
/// allocation is bounded by the caller's limit and not by the input size.
///
/// Widths are tracked as running sums of per-character advances, so the cost is linear in `text`.
fn wrap(text: &str, size: f32, max_w: f32, max_lines: usize, width_of: impl FnMut(char) -> u32) -> Vec<String> {
    wrap_ex(text, size, 0.0, max_w, max_lines, width_of, None)
}

/// [`wrap`] for text with letter spacing: `extra` points follow every character (and count against `max_w`). When
/// `ends` is given, it gets one flag per returned line: `true` for the last line of a paragraph (the text between two
/// `\n`), which justified text leaves unstretched. With `extra == 0.0` the lines are those of `wrap`.
fn wrap_ex(
    text: &str,
    size: f32,
    extra: f32,
    max_w: f32,
    max_lines: usize,
    mut width_of: impl FnMut(char) -> u32,
    mut ends: Option<&mut Vec<bool>>,
) -> Vec<String> {
    let fits = |units: u64, chars: u64| units as f32 * size / 1000.0 + chars as f32 * extra <= max_w;
    let flag = |ends: &mut Option<&mut Vec<bool>>, last: bool| {
        if let Some(e) = ends.as_deref_mut() {
            e.push(last);
        }
    };
    let space = width_of(' ') as u64;
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let (mut line_units, mut line_chars) = (0u64, 0u64);
        for word in para.split(|c: char| c.is_whitespace() && c != '\u{a0}').filter(|w| !w.is_empty()) {
            let (word_units, word_chars) = word.chars().fold((0u64, 0u64), |(u, n), c| (u + width_of(c) as u64, n + 1));
            let (cand_units, cand_chars) =
                if line.is_empty() { (word_units, word_chars) } else { (line_units + space + word_units, line_chars + 1 + word_chars) };
            if fits(cand_units, cand_chars) {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                (line_units, line_chars) = (cand_units, cand_chars);
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
                flag(&mut ends, false);
                if out.len() >= max_lines {
                    return out;
                }
            }
            let mut cur = String::new();
            let (mut cur_units, mut cur_chars) = (0u64, 0u64);
            for ch in word.chars() {
                let cw = width_of(ch) as u64;
                if !cur.is_empty() && !fits(cur_units + cw, cur_chars + 1) {
                    out.push(std::mem::take(&mut cur));
                    flag(&mut ends, false);
                    if out.len() >= max_lines {
                        return out;
                    }
                    (cur_units, cur_chars) = (0, 0);
                }
                cur.push(ch);
                cur_units += cw;
                cur_chars += 1;
            }
            line = cur;
            (line_units, line_chars) = (cur_units, cur_chars);
        }
        out.push(line);
        flag(&mut ends, true);
        if out.len() >= max_lines {
            return out;
        }
    }
    out
}

struct Writer<'e> {
    buf: Vec<u8>,
    offsets: Vec<(usize, usize)>, // (id, offset)
    /// Set for an encrypted file: encrypts the strings of every object and the data of every stream as it is written.
    crypt: Option<Crypt<'e>>,
    /// For the many small appearance streams of the form fields.
    deflater: Deflater,
}

impl<'e> Writer<'e> {
    fn new(crypt: Option<Crypt<'e>>) -> Self {
        Writer { buf: b"%PDF-2.0\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: Vec::new(), crypt, deflater: Deflater::default() }
    }

    /// Writes object `id`, whose text is `body`. In an encrypted file every string in `body` (literal or hex) is
    /// written as an encrypted hex string.
    fn obj(&mut self, id: usize, body: Vec<u8>) {
        let body = match self.crypt.as_mut() {
            Some(c) => c.strings(body, None),
            None => body,
        };
        self.put_obj(id, &body);
    }

    /// Writes object `id` as it is.
    fn put_obj(&mut self, id: usize, body: &[u8]) {
        self.offsets.push((id, self.buf.len()));
        self.buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        self.buf.extend_from_slice(body);
        self.buf.extend_from_slice(b"\nendobj\n");
    }

    /// Writes stream object `id`: `dict` (which holds the `/Length` of `data`) and then `data`. In an encrypted file
    /// the strings of `dict` and the data are encrypted, and `/Length` is the length of the encrypted data.
    fn stream(&mut self, id: usize, dict: String, data: Vec<u8>) {
        match self.crypt.as_mut() {
            None => {
                let mut body = dict.into_bytes();
                body.extend_from_slice(b"\nstream\n");
                body.extend_from_slice(&data);
                body.extend_from_slice(b"\nendstream");
                self.put_obj(id, &body);
            }
            Some(c) => {
                let dict = c.strings(dict.into_bytes(), Some(crypt::encrypted_len(data.len())));
                self.offsets.push((id, self.buf.len()));
                self.buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
                self.buf.extend_from_slice(&dict);
                self.buf.extend_from_slice(b"\nstream\n");
                c.encrypt_into(&mut self.buf, &data);
                self.buf.extend_from_slice(b"\nendstream\nendobj\n");
            }
        }
    }

    /// Fails with [`Error::TooLarge`] when the objects take 10^10 bytes or more: the xref could not write their offsets.
    fn finish(mut self, info_id: Option<usize>) -> Result<Vec<u8>, Error> {
        check_file_len(self.buf.len())?;
        self.offsets.sort_unstable();
        let mut n = self.offsets.last().map(|o| o.0).unwrap_or(0) + 1;
        // The encryption dictionary is the object after the last one. It is written as it is: its strings are the
        // keys and are not encrypted, and the trailer names it.
        let mut encrypt = String::new();
        if let Some(c) = self.crypt.take() {
            self.put_obj(n, c.dictionary());
            encrypt = format!(" /Encrypt {n} 0 R");
            n += 1;
        }
        let xref = self.buf.len();
        self.buf.extend_from_slice(format!("xref\n0 {n}\n0000000000 65535 f \n").as_bytes());
        for (i, (id, off)) in self.offsets.iter().enumerate() {
            // An entry carries no id, so a gap would put every later offset under the wrong object.
            assert_eq!(*id, i + 1, "object ids must be contiguous from 1 for the xref to be in id order");
            self.buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        // ISO 32000-2 14.4: /ID is required in PDF 2.0, two byte strings of at least
        // 16 bytes. Derived from the body so output stays deterministic (an encrypted file's body holds random
        // IVs, so its ID differs on every render); both halves are equal because every file is a new, unmodified
        // document. The ID is never encrypted.
        let id: String = [0xcbf2_9ce4_8422_2325u64, 0x6c62_272e_07bb_0142]
            .iter()
            .map(|&seed| format!("{:016X}", fnv1a64(seed, &self.buf)))
            .collect();
        let info = info_id.map(|i| format!(" /Info {i} 0 R")).unwrap_or_default();
        self.buf.extend_from_slice(
            format!("trailer\n<< /Size {n} /Root 1 0 R{info}{encrypt} /ID [<{id}> <{id}>] >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        Ok(self.buf)
    }
}

/// The xref writes each offset in 10 digits, and every object starts below the length written so far.
fn check_file_len(len: usize) -> Result<(), Error> {
    if len as u64 >= MAX_FILE_BYTES {
        return Err(Error::TooLarge(format!("the objects take {len} bytes; the xref table holds offsets below {MAX_FILE_BYTES}")));
    }
    Ok(())
}

fn fnv1a64(seed: u64, data: &[u8]) -> u64 {
    data.iter().fold(seed, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_whose_offsets_need_eleven_digits_is_refused() {
        assert!(check_file_len(9_999_999_999).is_ok());
        assert!(matches!(check_file_len(10_000_000_000), Err(Error::TooLarge(_))));
    }

    #[test]
    #[should_panic(expected = "contiguous")]
    fn a_gap_in_the_object_ids_is_not_written_as_an_xref() {
        let mut w = Writer::new(None);
        w.obj(1, b"<< >>".to_vec());
        w.obj(3, b"<< >>".to_vec());
        let _ = w.finish(None);
    }

    /// A reused compressor gives the bytes a fresh one does, whatever it compressed before.
    #[test]
    fn a_reused_deflater_writes_the_bytes_of_a_fresh_compressor() {
        let big: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let streams: [&[u8]; 8] = [b"0 g 0 0 8 8 re f", b"", &big, b"q 1 0 0 1 0 0 cm Q\n", b"x", b"0 g 0 0 8 8 re f", &big, b""];
        let mut z = Deflater::default();
        for s in streams {
            assert_eq!(z.deflate(s), deflate(s));
        }
    }

    /// `/Lang` is ASCII after validation, so the UTF-16BE branch is only reachable here.
    #[test]
    fn pdf_text_string_is_literal_for_printable_ascii_and_utf16be_otherwise() {
        assert_eq!(pdf_text_string("en-GB"), "(en-GB)");
        assert_eq!(pdf_text_string("a(b)c\\d"), "(a\\(b\\)c\\\\d)");
        assert_eq!(pdf_text_string("\u{e9}"), "<FEFF00E9>");
        assert_eq!(pdf_text_string("a\n"), "<FEFF0061000A>");
        // U+1F389 is a surrogate pair in UTF-16.
        assert_eq!(pdf_text_string("\u{1F389}"), "<FEFFD83CDF89>");
    }

    fn capped(cap: usize) -> Layout<'static> {
        let mut limits = Limits::default();
        limits.max_content_bytes = cap;
        Layout::new(Vec::new(), limits, PageSetup::default())
    }

    /// An SVG is appended element by element through `append`, so the page buffer never passes the cap: the
    /// write that exactly fills it fits, one byte less fails, and nothing is written past the cap on the way.
    #[test]
    fn an_svg_never_writes_past_the_content_cap() {
        let rects = r#"<rect width="1" height="1" stroke="red" fill-opacity="0.5"/>"#.repeat(300);
        let svg = Svg::parse(format!(r#"<svg viewBox="0 0 10 10">{rects}</svg>"#).as_bytes()).unwrap();
        let mut lay = capped(1 << 20);
        lay.svg(&svg, 100.0).unwrap();
        let n = lay.content_total();
        assert!(n > 10_000);
        let mut lay = capped(n);
        lay.svg(&svg, 100.0).unwrap();
        assert_eq!(lay.content_total(), n);
        for cap in [0, 1, 40, 500, n / 2, n - 1] {
            let mut lay = capped(cap.max(1));
            assert!(matches!(lay.svg(&svg, 100.0), Err(Error::TooLarge(_))), "cap {cap}");
            assert!(lay.content_total() <= cap.max(1), "cap {cap}: {} bytes written", lay.content_total());
        }
    }

    /// A line is checked before it is written: a failed write leaves the page buffer untouched, so the buffer
    /// never holds more than the cap, however long the line is.
    #[test]
    fn a_failed_write_leaves_the_page_buffer_within_the_cap() {
        let cap = 4096;
        let huge = "x".repeat(1 << 20);
        let mut lay = capped(cap);
        assert!(matches!(lay.put_text(0, MARGIN, 100.0, Font::Helvetica, 12.0, &huge), Err(Error::TooLarge(_))));
        assert_eq!(lay.cur().content.len(), 0);
        assert!(lay.cur().content.capacity() < cap, "no room was reserved for the rejected line");

        let mut lay = capped(cap);
        lay.put_text(0, MARGIN, 100.0, Font::Helvetica, 12.0, "short").unwrap();
        let before = lay.cur().content.len();
        assert!(matches!(lay.put_text(0, MARGIN, 100.0, Font::Helvetica, 12.0, &huge), Err(Error::TooLarge(_))));
        assert_eq!(lay.cur().content.len(), before);
        assert!(lay.content_total() <= cap);
    }

    /// The write that exactly fills the cap succeeds; one byte less room fails without writing. The text has
    /// a backslash, parentheses, a Latin-1 character (four bytes as an octal escape) and a character outside
    /// WinAnsi (written as `?`), so a miscount of any escape fails.
    #[test]
    fn a_write_that_exactly_fills_the_cap_fits() {
        const TEXT: &str = "a (b) \u{e9} \\ \u{2603}";
        let expected = format!("BT /F{} 10 Tf {:.2} 100.00 Td (a \\(b\\) \\351 \\\\ ?) Tj ET\n", Font::Courier.index() + 1, MARGIN);
        let n = expected.len();
        let mut lay = capped(n);
        lay.put_text(0, MARGIN, 100.0, Font::Courier, 10.0, TEXT).unwrap();
        assert_eq!(lay.cur().content, expected.as_bytes());
        let mut lay = capped(n - 1);
        assert!(matches!(lay.put_text(0, MARGIN, 100.0, Font::Courier, 10.0, TEXT), Err(Error::TooLarge(_))));
        assert_eq!(lay.cur().content.len(), 0);
    }

    /// A custom-font write is `prefix + 4 bytes per character + 8`. The text has multi-byte characters, so
    /// counting bytes instead of characters, or two bytes per character, would miss the cap.
    #[test]
    fn a_custom_write_that_exactly_fills_the_cap_fits() {
        const TEXT: &str = "h\u{e9}llo w\u{f6}rld \u{2603}\u{2603}";
        let mut doc = Document::new();
        doc.add_font(include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf").to_vec()).unwrap();
        let layout = |cap: usize| {
            let fonts = doc
                .fonts
                .iter()
                .map(|f| FontRt { data: &f.data, info: &f.info, glyphs: truetype::Glyphs::new(&f.data).unwrap(), referenced: false, gids: BTreeSet::new(), unicode: BTreeMap::new() })
                .collect();
            let mut limits = Limits::default();
            limits.max_content_bytes = cap;
            Layout::new(fonts, limits, PageSetup::default())
        };
        let prefix = format!("BT /F{} 10 Tf {:.2} 100.00 Td <", CUSTOM_FONT_FIRST, MARGIN);
        let chars = TEXT.chars().count();
        assert!(TEXT.len() > chars && chars > 8);
        let n = prefix.len() + 4 * chars + "> Tj ET\n".len();

        let mut lay = layout(n);
        lay.put_custom(0, MARGIN, 100.0, 0, 10.0, TEXT).unwrap();
        let written = lay.cur().content.clone();
        assert_eq!(written.len(), n);
        assert!(written.starts_with(prefix.as_bytes()) && written.ends_with(b"> Tj ET\n"));

        let mut lay = layout(n - 1);
        assert!(matches!(lay.put_custom(0, MARGIN, 100.0, 0, 10.0, TEXT), Err(Error::TooLarge(_))));
        assert_eq!(lay.cur().content.len(), 0);
    }
}
