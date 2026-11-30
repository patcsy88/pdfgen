//! Minimal PDF report generation: wrapped text, fonts, tables, images (raw RGB/gray and JPEG) and explicit
//! page breaks.
//!
//! Text uses the PDF base-14 faces Helvetica, Helvetica-Bold, Courier and Courier-Bold with WinAnsi encoding
//! (ASCII and Latin-1; other characters render as `?`), or a TrueType font added with `Document::add_font`.
//! The base-14 faces are not embedded; their widths and descriptor metrics come from the Adobe core-14 AFM
//! files vendored in `core/afm/`. An added font is subset to the glyphs used and embedded, and any character
//! it has a glyph for is written as that glyph and mapped back to Unicode for copying and searching.
//! There is no text shaping: no kerning, ligatures, bidirectional text or complex-script support.

mod fontdata;
mod truetype;

/// Largest font file `Document::add_font` accepts.
pub use truetype::MAX_FONT_BYTES;

use fontdata::Metrics;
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
/// Largest text size `render` accepts: one line (`size * LEADING`) exactly fills the text area of a page.
/// Table font sizes keep [`MAX_FONT_SIZE`]; a row too tall for a page fails with [`Error::RowTooTall`].
const MAX_TEXT_SIZE: f32 = (PAGE_H - 2.0 * MARGIN) / LEADING;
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
/// Resource number of the first added font on a page (`/F5`); `/F1` to `/F4` are the built-in faces.
const CUSTOM_FONT_FIRST: usize = 5;
// The xref writes every offset in the 10 digits the format fixes, so a file may not reach 10^10 bytes. The
// output is the deflated page content plus the image data and the font files text used, all counted against
// `MAX_CONTENT_BYTES` (deflate grows incompressible input by well under 1%), plus per-object overhead of a few MiB.
const _: () = assert!(MAX_CONTENT_BYTES as u64 * 2 < 10_000_000_000);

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

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Raw pixel buffer length does not match width * height * channels.
    BadImageData(String),
    /// JPEG stream could not be parsed or uses an unsupported colour model.
    BadJpeg(String),
    /// Table has no columns, or a row has more cells than columns.
    BadTable(String),
    /// A table row is taller than a full page, or taller than a page together with the table header.
    RowTooTall,
    /// A font size, column width or image width is NaN, infinite, not positive, or above its limit, or a
    /// column width leaves no room inside its cell padding.
    BadDimension(String),
    /// The document would exceed `MAX_PAGES` (10 000) pages, or `MAX_CONTENT_BYTES` (256 MiB) bytes of
    /// uncompressed page content, image data and font data (the files of the added fonts text uses, and
    /// the subsets written from them).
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
    /// `A-Z a-z 0-9 . _ -`; no block, or no text or image block, to link; a block that is already a link. `render`
    /// returns it too for a bad or repeated anchor name and for a link to an anchor that is never added.
    BadLink(String),
    /// A bookmark is not valid, found by `render`: an empty title, a title over `MAX_BOOKMARK_TITLE_BYTES` (1024)
    /// bytes or with a control character other than TAB, LF and CR, a level outside 1 to 8, or a level more than
    /// one deeper than the bookmark before it (the first is 1).
    BadBookmark(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadImageData(m) => write!(f, "bad image data: {m}"),
            Error::BadJpeg(m) => write!(f, "bad jpeg: {m}"),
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
/// dictionary, and `language` to the catalog's `/Lang`.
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
        let mut out = String::from("<FEFF");
        for u in s.encode_utf16() {
            out.push_str(&format!("{u:04X}"));
        }
        out.push('>');
        out
    }
}

impl Metadata {
    /// The XMP packet for `self`, which must not be empty.
    fn xmp(&self) -> String {
        let mut x = String::from(concat!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n",
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
            "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">\n",
        ));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Helvetica,
    HelveticaBold,
    Courier,
    CourierBold,
}

impl Font {
    pub const ALL: [Font; 4] = [
        Font::Helvetica,
        Font::HelveticaBold,
        Font::Courier,
        Font::CourierBold,
    ];

    fn index(self) -> usize {
        self as usize
    }

    pub fn base_name(self) -> &'static str {
        match self {
            Font::Helvetica => "Helvetica",
            Font::HelveticaBold => "Helvetica-Bold",
            Font::Courier => "Courier",
            Font::CourierBold => "Courier-Bold",
        }
    }

    fn metrics(self) -> &'static Metrics {
        match self {
            Font::Helvetica => &fontdata::HELVETICA,
            Font::HelveticaBold => &fontdata::HELVETICA_BOLD,
            Font::Courier => &fontdata::COURIER,
            Font::CourierBold => &fontdata::COURIER_BOLD,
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
        Ok(Image { width, height, data: ImageData::Rgb(data) })
    }

    /// 8-bit grayscale, row-major, `width * height` bytes.
    pub fn gray(width: u32, height: u32, data: Vec<u8>) -> Result<Image, Error> {
        check_len(width, height, 1, data.len())?;
        Ok(Image { width, height, data: ImageData::Gray(data) })
    }

    /// 8-bit baseline/progressive JPEG, embedded unchanged. Gray and RGB only.
    pub fn jpeg(bytes: Vec<u8>) -> Result<Image, Error> {
        let (width, height, components) = parse_jpeg(&bytes)?;
        if components != 1 && components != 3 {
            return Err(Error::BadJpeg(format!("{components} components unsupported")));
        }
        Ok(Image { width, height, data: ImageData::Jpeg { bytes, components } })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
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
    /// `width` in points; height follows the aspect ratio.
    Image { image: Image, width: f32 },
    PageBreak,
    /// Names the place of the next content (the top of its first line, row or image) for [`Link::Anchor`].
    /// Add it before the block it names. See [`Document::add_anchor`].
    Anchor { name: String },
    /// A bookmark for the place of the next content, nested by `level` (1 to 8). See [`Document::add_bookmark`].
    Bookmark { title: String, level: u8 },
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
    /// Text at the left margin (x = 50).
    pub left: Option<String>,
    /// Text centred on the page (x = 297.5).
    pub center: Option<String>,
    /// Text ending at the right margin (x = 545).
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
/// is wider than the text width (495 pt).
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

#[derive(Debug, Clone, Default)]
pub struct Document {
    blocks: Vec<Block>,
    fonts: Vec<CustomFont>,
    limits: Limits,
    metadata: Metadata,
    header_footer: HeaderFooter,
    /// `(block index, link)`, ascending by index.
    links: Vec<(usize, Link)>,
}

impl Document {
    pub fn new() -> Document {
        Document::default()
    }

    pub fn add(&mut self, block: Block) -> &mut Self {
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

    /// Sets the limits of this document. Call it before `add_font`: the font limits and the content-bytes
    /// limit apply when a font is added; pages, columns and content bytes apply at `render`. A clone keeps the
    /// limits.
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

    pub fn add_image(&mut self, image: Image, width: f32) -> &mut Self {
        self.add(Block::Image { image, width })
    }

    pub fn add_page_break(&mut self) -> &mut Self {
        self.add(Block::PageBreak)
    }

    /// Names the place of the next content (the top of the next text line, table or image) as an anchor for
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

    /// Makes the most recently added block a link to `link`: the whole text block or image is clickable. Fails
    /// with [`Error::BadLink`], leaving the document unchanged, if `link` is not valid, there is no block, the
    /// last block is not text or an image, or it is already a link. A link to an anchor is resolved by `render`.
    pub fn link_last(&mut self, link: Link) -> Result<(), Error> {
        link.check()?;
        let Some(i) = self.blocks.len().checked_sub(1) else {
            return Err(Error::BadLink("there is no block to link".into()));
        };
        if !matches!(self.blocks[i], Block::Text { .. } | Block::FontText { .. } | Block::Image { .. }) {
            return Err(Error::BadLink("the last block is not text or an image".into()));
        }
        if self.links.last().is_some_and(|(b, _)| *b == i) {
            return Err(Error::BadLink("the last block is already a link".into()));
        }
        self.links.push((i, link));
        Ok(())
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

    /// Index into `self.fonts` for `id`, or [`Error::BadFont`] if this document does not hold that font.
    fn font_index(&self, id: FontId) -> Result<usize, Error> {
        match self.fonts.get(id.index as usize) {
            Some(f) if f.uid == id.uid => Ok(id.index as usize),
            _ => Err(Error::BadFont("font id does not belong to this document".into())),
        }
    }

    /// Lay out all blocks and serialise a PDF 2.0 file.
    ///
    /// Fails with [`Error::BadDimension`] before any layout if a text size is not in `[1, 618.33]` (one line
    /// as tall as the page's text area), a table font size is not in `[1, 1000]`, a column width is not
    /// finite and above 8 (twice the cell padding), the columns together reach beyond x = 32767, a table
    /// has more than `max_columns` columns (default 256), or an image width is not positive and finite. An image wider than the text
    /// area is scaled down.
    ///
    /// Fails with [`Error::RowTooTall`] if a table row, together with the table's header if it has one,
    /// is taller than a page.
    ///
    /// Fails with [`Error::BadDimension`] during layout if an image would render with a side that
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
    pub fn render(&self) -> Result<Vec<u8>, Error> {
        self.check_nav()?;
        for b in &self.blocks {
            match b {
                Block::Text { size, .. } => check_dim("text size", *size, MIN_FONT_SIZE, MAX_TEXT_SIZE)?,
                Block::FontText { font, size, .. } => {
                    self.font_index(*font)?;
                    check_dim("text size", *size, MIN_FONT_SIZE, MAX_TEXT_SIZE)?
                }
                Block::Table(t) => check_table_dims(t, self.limits.max_columns)?,
                Block::Image { width, .. } => check_dim("image width", *width, 0.0, f32::MAX)?,
                Block::PageBreak => {}
                Block::Anchor { .. } | Block::Bookmark { .. } => {}
            }
        }
        let fonts = self
            .fonts
            .iter()
            .map(|f| Ok(FontRt { data: &f.data, info: &f.info, glyphs: truetype::Glyphs::new(&f.data)?, referenced: false, gids: BTreeSet::new(), unicode: BTreeMap::new() }))
            .collect::<Result<Vec<_>, Error>>()?;
        let mut lay = Layout::new(fonts, self.limits);
        lay.metadata = if self.metadata.is_empty() { None } else { Some(&self.metadata) };
        let mut next_link = 0;
        for (i, b) in self.blocks.iter().enumerate() {
            if let Some((_, l)) = self.links.get(next_link).filter(|(at, _)| *at == i) {
                lay.links.push(l);
                lay.active = Some(lay.links.len() - 1);
                next_link += 1;
            }
            match b {
                Block::Text { text, font, size } => lay.text(text, Face::Std(*font), *size)?,
                Block::FontText { text, font, size } => lay.text(text, Face::Custom(self.font_index(*font)?), *size)?,
                Block::Table(t) => lay.table(t)?,
                Block::Image { image, width } => lay.image(image, *width)?,
                Block::PageBreak => lay.new_page()?,
                Block::Anchor { name } => lay.mark(MarkKind::Anchor(name))?,
                Block::Bookmark { title, level } => lay.mark(MarkKind::Bookmark { title, level: *level })?,
            }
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
        lay.finish()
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

fn check_table_dims(t: &Table, max_columns: usize) -> Result<(), Error> {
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
    if !(total <= MAX_COORD - MARGIN) {
        return Err(Error::BadDimension(format!("column widths add up to {total}, more than {}", MAX_COORD - MARGIN)));
    }
    Ok(())
}

/// Wraps each cell of `row` into its column and returns the lines plus the row height.
///
/// Wrapping stops at the first cell that already needs more than a page: the row is rejected as
/// [`Error::RowTooTall`] whatever its other cells hold, so they are neither wrapped nor allocated.
fn layout_row(row: &[String], is_header: bool, t: &Table) -> (Vec<Vec<String>>, f32) {
    let font = if is_header { Font::HelveticaBold } else { Font::Helvetica };
    let size = t.font_size;
    // One line more than fits a page: enough lines to be certain the row is too tall.
    let max_lines = ((PAGE_H - 2.0 * MARGIN) / (size * LEADING)) as usize + 2;
    let mut cells = Vec::with_capacity(t.column_widths.len());
    let mut lines = 1;
    for (i, w) in t.column_widths.iter().enumerate() {
        let cell = wrap(row.get(i).map(String::as_str).unwrap_or(""), size, w - 2.0 * CELL_PAD, max_lines, |c| font.char_width(c));
        let n = cell.len();
        lines = lines.max(n);
        cells.push(cell);
        if n >= max_lines {
            break;
        }
    }
    (cells, lines as f32 * size * LEADING + 2.0 * CELL_PAD)
}

struct PageBuf {
    content: Vec<u8>,
    images: Vec<usize>,
}

/// A face for one block of text: a built-in font or the index of an added font.
#[derive(Clone, Copy)]
enum Face {
    Std(Font),
    Custom(usize),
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

/// An anchor or bookmark and, once content follows it, its `(page index, top y)`.
struct Mark<'a> {
    kind: MarkKind<'a>,
    place: (usize, f32),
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
    /// Set by `render` when the document has any metadata.
    metadata: Option<&'a Metadata>,
    /// Anchors and bookmarks in document order; the first `marks_placed` have a place.
    marks: Vec<Mark<'a>>,
    marks_placed: usize,
    /// The links of the linked blocks laid out so far, and the one being laid out.
    links: Vec<&'a Link>,
    active: Option<usize>,
    quads: Vec<Quad>,
    /// Bytes charged for annotations and bookmarks; counted against `limits.max_content_bytes`.
    nav_bytes: usize,
}

impl<'a> Layout<'a> {
    fn new(fonts: Vec<FontRt<'a>>, limits: Limits) -> Self {
        Layout {
            pages: vec![PageBuf { content: Vec::new(), images: Vec::new() }],
            done_bytes: 0,
            y: PAGE_H - MARGIN,
            images: Vec::new(),
            image_bytes: 0,
            fonts,
            font_bytes: 0,
            limits,
            metadata: None,
            marks: Vec::new(),
            marks_placed: 0,
            links: Vec::new(),
            active: None,
            quads: Vec::new(),
            nav_bytes: 0,
        }
    }

    fn at_top(&self) -> bool {
        self.y >= PAGE_H - MARGIN - 0.01
    }

    fn new_page(&mut self) -> Result<(), Error> {
        if self.pages.len() >= self.limits.max_pages {
            return Err(Error::TooLarge(format!("more than {} pages", self.limits.max_pages)));
        }
        self.done_bytes += self.cur().content.len();
        self.pages.push(PageBuf { content: Vec::new(), images: Vec::new() });
        self.y = PAGE_H - MARGIN;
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

    /// Adds an anchor or bookmark; its place is set by the next content. A bookmark is charged to the cap.
    fn mark(&mut self, kind: MarkKind<'a>) -> Result<(), Error> {
        if let MarkKind::Bookmark { title, .. } = kind {
            self.nav_bytes += 192 + pdf_text_string(title).len();
            self.check_size()?;
        }
        self.marks.push(Mark { kind, place: (0, 0.0) });
        Ok(())
    }

    /// Gives every marker without a place the top of the content about to be put on `page`.
    fn place_marks(&mut self, page: usize, top: f32) {
        for m in &mut self.marks[self.marks_placed..] {
            m.place = (page, top);
        }
        self.marks_placed = self.marks.len();
    }

    /// Records a clickable rectangle for the linked block being laid out, if there is one, and charges it to the
    /// cap (the caller checks the size).
    fn quad(&mut self, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
        let Some(link) = self.active else { return };
        let first_on_page = self.quads.last().map_or(true, |q| q.link != link || q.page != page);
        self.nav_bytes += 96;
        if first_on_page {
            self.nav_bytes += 192
                + match self.links[link] {
                    Link::Uri(u) => pdf_text_string(u).len(),
                    Link::Anchor(_) => 0,
                };
        }
        self.quads.push(Quad { link, page, x0, y0, x1, y1 });
    }

    /// Writes `s` in built-in `font` to page `page`.
    fn put_text(&mut self, page: usize, x: f32, y: f32, font: Font, size: f32, s: &str) -> Result<(), Error> {
        const TAIL: &[u8] = b") Tj ET\n";
        let head = format!("BT /F{} {} Tf {:.2} {:.2} Td (", font.index() + 1, size, x, y);
        // Exact output length, so the cap is checked before a byte is written.
        let body: usize = s
            .chars()
            .map(|ch| match winansi_code(ch) {
                b'(' | b')' | b'\\' => 2,
                0x80..=0xFF => 4,
                _ => 1,
            })
            .sum();
        let total = head.len() + body + TAIL.len();
        self.room(total)?;
        if page + 1 < self.pages.len() {
            self.done_bytes += total;
        }
        let c = &mut self.pages[page].content;
        c.reserve(total);
        c.extend_from_slice(head.as_bytes());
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
        c.extend_from_slice(TAIL);
        Ok(())
    }

    /// Writes `s` in added font `i` as two-byte glyph ids (Identity-H) and records the glyphs it uses.
    fn put_custom(&mut self, page: usize, x: f32, y: f32, i: usize, size: f32, s: &str) -> Result<(), Error> {
        const TAIL: &[u8] = b"> Tj ET\n";
        let head = format!("BT /F{} {} Tf {:.2} {:.2} Td <", CUSTOM_FONT_FIRST + i, size, x, y);
        // Every character is four hex digits, so the output length is known before anything is written.
        let total = head.len() + 4 * s.chars().count() + TAIL.len();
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
            f.gids.insert(gid);
            if gid != 0 {
                f.unicode.entry(gid).or_insert(ch);
            }
            for shift in [12u32, 8, 4, 0] {
                c.push(b"0123456789ABCDEF"[usize::from((gid >> shift) & 0xF)]);
            }
        }
        c.extend_from_slice(TAIL);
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

    fn text(&mut self, text: &str, face: Face, size: f32) -> Result<(), Error> {
        let lh = size * LEADING;
        // More lines than the remaining pages can hold make `new_page` fail with `TooLarge`, so wrapping
        // further would only allocate lines that are never placed.
        let per_page = ((PAGE_H - 2.0 * MARGIN) / lh) as usize + 1;
        let max_lines = (self.limits.max_pages - self.pages.len() + 1) * per_page + 1;
        let max_w = PAGE_W - 2.0 * MARGIN;
        let lines = match face {
            Face::Std(font) => wrap(text, size, max_w, max_lines, |c| font.char_width(c)),
            Face::Custom(i) => {
                self.use_font(i);
                self.check_size()?;
                let g = &mut self.fonts[i].glyphs;
                // A zero advance still counts as 1/1000 em, so a font whose every advance is 0 cannot put a whole
                // paragraph on one line.
                wrap(text, size, max_w, max_lines, |c| g.glyph(c).1.max(1))
            }
        };
        for line in lines {
            if self.y - lh < MARGIN && !self.at_top() {
                self.new_page()?;
            }
            let top = self.y;
            if self.marks_placed < self.marks.len() {
                self.place_marks(self.last(), top);
            }
            self.y -= lh;
            let y = self.y + size * 0.2;
            match face {
                Face::Std(font) => self.put_text(self.last(), MARGIN, y, font, size, &line)?,
                Face::Custom(i) => self.put_custom(self.last(), MARGIN, y, i, size, &line)?,
            }
            if self.active.is_some() {
                let w = match face {
                    Face::Std(font) => font.text_width(&line, size),
                    Face::Custom(i) => {
                        let g = &mut self.fonts[i].glyphs;
                        line.chars().map(|c| u64::from(g.glyph(c).1.max(1))).sum::<u64>() as f32 * size / 1000.0
                    }
                };
                if w > 0.0 {
                    self.quad(self.last(), MARGIN, self.y, MARGIN + w, top);
                }
            }
            self.check_size()?;
        }
        self.y -= size * 0.4; // paragraph gap
        Ok(())
    }

    fn table(&mut self, t: &Table) -> Result<(), Error> {
        let ncols = t.column_widths.len();
        if ncols == 0 {
            return Err(Error::BadTable("no columns".into()));
        }
        let too_wide = |r: &Vec<String>| r.len() > ncols;
        if t.header.iter().any(too_wide) || t.rows.iter().any(too_wide) {
            return Err(Error::BadTable("row has more cells than columns".into()));
        }
        let size = t.font_size;
        let max_row_h = PAGE_H - 2.0 * MARGIN;

        let header = t.header.as_ref().map(|h| layout_row(h, true, t));
        let header_h = header.as_ref().map_or(0.0, |(_, h)| *h);
        if header_h > max_row_h {
            return Err(Error::RowTooTall);
        }
        let mut rows = t.rows.iter().map(|r| layout_row(r, false, t)).peekable();
        if let Some((cells, h)) = &header {
            // The header goes with the first row: drawn alone at the bottom of a page it would be repeated
            // above that row on the next one. A pair that cannot fit even a fresh page is rejected in the
            // row loop below, so it is not worth a new page here.
            let first_h = rows.peek().map_or(0.0, |(_, rh)| *rh);
            // Subtract in the order the row loop below does, `(y - header) - row`: float32 rounds `y - (header +
            // row)` differently when the pair fills the space exactly, and the header would be drawn anyway.
            if self.y - h - first_h < MARGIN && !self.at_top() && h + first_h <= max_row_h {
                self.new_page()?;
            }
            self.draw_row(cells, Font::HelveticaBold, size, *h, &t.column_widths, true)?;
        }
        for (cells, h) in rows {
            // A row that cannot fit under the header repeated on a fresh page can never be placed.
            if header_h + h > max_row_h {
                return Err(Error::RowTooTall);
            }
            if self.y - h < MARGIN && !self.at_top() {
                self.new_page()?;
                if let Some((hc, hh)) = &header {
                    self.draw_row(hc, Font::HelveticaBold, size, *hh, &t.column_widths, true)?;
                }
            }
            self.draw_row(&cells, Font::Helvetica, size, h, &t.column_widths, false)?;
        }
        self.y -= size * 0.6;
        Ok(())
    }

    fn draw_row(&mut self, cells: &[Vec<String>], font: Font, size: f32, h: f32, widths: &[f32], shade: bool) -> Result<(), Error> {
        let top = self.y;
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), top);
        }
        let lh = size * LEADING;
        let mut x = MARGIN;
        for (i, lines) in cells.iter().enumerate() {
            let w = widths[i];
            let mut op = String::new();
            if shade {
                op.push_str(&format!("0.9 g {:.2} {:.2} {:.2} {:.2} re f 0 g\n", x, top - h, w, h));
            }
            op.push_str(&format!("0.5 w {:.2} {:.2} {:.2} {:.2} re S\n", x, top - h, w, h));
            self.append(op.as_bytes())?;
            for (n, line) in lines.iter().enumerate() {
                let y = top - CELL_PAD - (n as f32 + 1.0) * lh + size * 0.2 + (lh - size) / 2.0;
                self.put_text(self.last(), x + CELL_PAD, y, font, size, line)?;
                // Checked per line: a cell holds up to hundreds of lines of ~0.5 MB each, and the cap must stop
                // the writing before the whole cell is in memory.
                self.check_size()?;
            }
            x += w;
        }
        self.y = top - h;
        Ok(())
    }

    fn image(&mut self, img: &'a Image, width: f32) -> Result<(), Error> {
        let max_h = PAGE_H - 2.0 * MARGIN;
        let max_w = PAGE_W - 2.0 * MARGIN;
        let mut w = width.min(max_w);
        let mut h = w * img.height as f32 / img.width as f32;
        if h > max_h {
            h = max_h;
            w = h * img.width as f32 / img.height as f32;
        }
        if !(w > 0.0 && h > 0.0) {
            return Err(Error::BadDimension(format!("image renders with a zero-sized side ({w} x {h})")));
        }
        if self.y - h < MARGIN && !self.at_top() {
            self.new_page()?;
        }
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), self.y);
        }
        // Every block owns its own `Image`, so a pointer-identity lookup never hits: one XObject per block.
        self.images.push(img);
        self.image_bytes += match &img.data {
            ImageData::Rgb(d) | ImageData::Gray(d) => d.len(),
            ImageData::Jpeg { bytes, .. } => bytes.len(),
        };
        let idx = self.images.len() - 1;
        let y = self.y - h;
        self.cur().images.push(idx);
        // Two decimals, except for a side under 0.01 pt: `{:.2}` would print 0.00, a singular matrix.
        let side = |v: f32| if v >= 0.01 { format!("{v:.2}") } else { format!("{v}") };
        let op = format!("q {} 0 0 {} {:.2} {:.2} cm /Im{} Do Q\n", side(w), side(h), MARGIN, y, idx + 1);
        self.append(op.as_bytes())?;
        self.quad(self.last(), MARGIN, y, MARGIN + w, y + h);
        self.y = y - 8.0;
        self.check_size()
    }

    /// Draws the headers and footers on every page (the only place that does), after the last block. `faces`
    /// are the header and footer fonts. Appends go through `room`, so the content cap holds.
    fn decorate(&mut self, hf: &HeaderFooter, faces: [Face; 2]) -> Result<(), Error> {
        let pages = self.pages.len();
        let last_no = u64::from(hf.first_page_number) + pages as u64 - 1;
        let text_w = PAGE_W - 2.0 * MARGIN;
        let bands = [("header", &hf.header, faces[0], PAGE_H - BAND_OFFSET), ("footer", &hf.footer, faces[1], BAND_OFFSET)];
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
                        0 => MARGIN,
                        1 => PAGE_W / 2.0 - w / 2.0,
                        _ => PAGE_W - MARGIN - w,
                    };
                    placed.push((x, w, s));
                }
                if placed.windows(2).any(|p| p[1].0 < p[0].0 + p[0].1) {
                    return Err(Error::BadDimension(format!("{name} texts overlap on page {}", page + 1)));
                }
                for (x, _, s) in &placed {
                    match *face {
                        Face::Std(f) => self.put_text(page, *x, *y, f, band.size, s)?,
                        Face::Custom(i) => self.put_custom(page, *x, *y, i, band.size, s)?,
                    }
                    self.check_size()?;
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, Error> {
        // Object ids: 1 catalog, 2 pages, 3..=6 fonts, 7..=10 font descriptors, then images, then five
        // objects per added font that text used (Type0, CIDFont, descriptor, FontFile2, ToUnicode), then
        // (content, page) pairs.
        let first_image = 11usize;
        let first_font = first_image + self.images.len();
        let first_page = first_font + 5 * self.fonts.iter().filter(|f| f.referenced).count();
        let mut w = Writer::new();

        let next_id = first_page + 2 * self.pages.len();
        let has_dates = self.metadata.is_some_and(|m| m.created.is_some() || m.modified.is_some());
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
        let bookmarks: Vec<(&str, (usize, f32), u8)> = self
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
        catalog.push_str(" >>");
        w.obj(1, catalog.into_bytes());
        let kids: String = (0..self.pages.len()).map(|i| format!("{} 0 R ", first_page + 2 * i + 1)).collect();
        w.obj(2, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, self.pages.len()).into_bytes());
        for f in Font::ALL {
            let m = f.metrics();
            // ISO 32000-2 Table 109: FontDescriptor is required, also for the
            // standard 14 fonts. FirstChar/LastChar/Widths cover WinAnsi 32..=255;
            // codes this crate never emits (127..=159) have width 0.
            let widths: String = m.widths[32..=255].iter().map(|w| format!("{w} ")).collect();
            w.obj(
                3 + f.index(),
                format!(
                    "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 255 /Widths [{}] /FontDescriptor {} 0 R >>",
                    f.base_name(),
                    widths,
                    7 + f.index()
                )
                .into_bytes(),
            );
            let flags = if matches!(f, Font::Courier | Font::CourierBold) { 33 } else { 32 }; // FixedPitch? + Nonsymbolic
            w.obj(
                7 + f.index(),
                format!(
                    "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /MissingWidth 0 >>",
                    f.base_name(), flags, m.bbox[0], m.bbox[1], m.bbox[2], m.bbox[3],
                    m.italic_angle, m.ascent, m.descent, m.cap_height, m.stem_v
                )
                .into_bytes(),
            );
        }
        for (i, img) in self.images.iter().enumerate() {
            let (cs, filter, data) = match &img.data {
                ImageData::Rgb(d) => ("DeviceRGB", "FlateDecode", deflate(d)),
                ImageData::Gray(d) => ("DeviceGray", "FlateDecode", deflate(d)),
                ImageData::Jpeg { bytes, components } => (
                    if *components == 1 { "DeviceGray" } else { "DeviceRGB" },
                    "DCTDecode",
                    bytes.clone(),
                ),
            };
            let dict = format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{} /BitsPerComponent 8 /Filter /{} /Length {} >>",
                img.width, img.height, cs, filter, data.len()
            );
            w.stream(first_image + i, dict, data);
        }
        let mut fonts: String = Font::ALL.iter().map(|f| format!("/F{} {} 0 R ", f.index() + 1, 3 + f.index())).collect();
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
            let xo: String = p.images.iter().map(|&k| format!("/Im{} {} 0 R ", k + 1, first_image + k)).collect();
            let annots = match page_annots.get(i) {
                Some(s) if !s.is_empty() => format!(" /Annots [{}]", s.trim_end()),
                _ => String::new(),
            };
            w.obj(
                cid + 1,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R /Resources << /Font << {}>> /XObject << {}>> >>{} >>",
                    PAGE_W, PAGE_H, cid, fonts, xo, annots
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
            let xmp = m.xmp().into_bytes();
            w.stream(xmp_id, format!("<< /Type /Metadata /Subtype /XML /Length {} >>", xmp.len()), xmp);
        }
        let dest = |(page, y): (usize, f32)| format!("[{} 0 R /XYZ 0 {:.2} null]", first_page + 2 * page + 1, y);
        if !groups.is_empty() {
            let anchors: BTreeMap<&str, (usize, f32)> = self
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
                    Link::Anchor(n) => format!("/Dest {}", dest(anchors[n.as_str()])),
                };
                w.obj(
                    nav_first + k,
                    format!(
                        "<< /Type /Annot /Subtype /Link /Rect [{x0:.2} {y0:.2} {x1:.2} {y1:.2}] /QuadPoints [{}] /Border [0 0 0] {target} >>",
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
                d.push_str(&format!(" /Dest {} >>", dest(*place)));
                w.obj(id(i), d.into_bytes());
            }
        }
        Ok(w.finish(info_id))
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

/// Greedy word wrap; hard-breaks words wider than `max_w`. Returns between 1 and `max_lines` lines
/// (`max_lines` must be at least 1). Once that many lines exist the rest of `text` is not wrapped, so the
/// allocation is bounded by the caller's limit and not by the input size.
///
/// Widths are tracked as running sums of per-character advances, so the cost is linear in `text`.
fn wrap(text: &str, size: f32, max_w: f32, max_lines: usize, mut width_of: impl FnMut(char) -> u32) -> Vec<String> {
    let fits = |units: u64| units as f32 * size / 1000.0 <= max_w;
    let space = width_of(' ') as u64;
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut line_units = 0u64;
        for word in para.split(|c: char| c.is_whitespace() && c != '\u{a0}').filter(|w| !w.is_empty()) {
            let word_units: u64 = word.chars().map(|c| width_of(c) as u64).sum();
            let cand_units = if line.is_empty() { word_units } else { line_units + space + word_units };
            if fits(cand_units) {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                line_units = cand_units;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
                if out.len() >= max_lines {
                    return out;
                }
            }
            let mut cur = String::new();
            let mut cur_units = 0u64;
            for ch in word.chars() {
                let cw = width_of(ch) as u64;
                if !cur.is_empty() && !fits(cur_units + cw) {
                    out.push(std::mem::take(&mut cur));
                    if out.len() >= max_lines {
                        return out;
                    }
                    cur_units = 0;
                }
                cur.push(ch);
                cur_units += cw;
            }
            line = cur;
            line_units = cur_units;
        }
        out.push(line);
        if out.len() >= max_lines {
            return out;
        }
    }
    out
}

struct Writer {
    buf: Vec<u8>,
    offsets: Vec<(usize, usize)>, // (id, offset)
}

impl Writer {
    fn new() -> Self {
        Writer { buf: b"%PDF-2.0\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: Vec::new() }
    }

    fn obj(&mut self, id: usize, body: Vec<u8>) {
        self.offsets.push((id, self.buf.len()));
        self.buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        self.buf.extend_from_slice(&body);
        self.buf.extend_from_slice(b"\nendobj\n");
    }

    fn stream(&mut self, id: usize, dict: String, data: Vec<u8>) {
        let mut body = dict.into_bytes();
        body.extend_from_slice(b"\nstream\n");
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\nendstream");
        self.obj(id, body);
    }

    fn finish(mut self, info_id: Option<usize>) -> Vec<u8> {
        self.offsets.sort_unstable();
        let n = self.offsets.last().map(|o| o.0).unwrap_or(0) + 1;
        let xref = self.buf.len();
        self.buf.extend_from_slice(format!("xref\n0 {n}\n0000000000 65535 f \n").as_bytes());
        for (i, (id, off)) in self.offsets.iter().enumerate() {
            debug_assert_eq!(*id, i + 1, "object ids must be contiguous from 1 for the xref to be in id order");
            self.buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        // ISO 32000-2 14.4: /ID is required in PDF 2.0, two byte strings of at least
        // 16 bytes. Derived from the body so output stays deterministic; both halves
        // are equal because every file is a new, unmodified document.
        let id: String = [0xcbf2_9ce4_8422_2325u64, 0x6c62_272e_07bb_0142]
            .iter()
            .map(|&seed| format!("{:016X}", fnv1a64(seed, &self.buf)))
            .collect();
        let info = info_id.map(|i| format!(" /Info {i} 0 R")).unwrap_or_default();
        self.buf.extend_from_slice(
            format!("trailer\n<< /Size {n} /Root 1 0 R{info} /ID [<{id}> <{id}>] >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        self.buf
    }
}

fn fnv1a64(seed: u64, data: &[u8]) -> u64 {
    data.iter().fold(seed, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        Layout::new(Vec::new(), limits)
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
            Layout::new(fonts, limits)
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
