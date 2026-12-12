//! The converter of the HTML/CSS adapter (design note `docs/design/html-css.md`, sections 2 and 3): walks the
//! tree of `tokenize` and builds the blocks, links, roles, anchors and bookmarks a caller would add by hand.
//!
//! The page is converted into a scratch [`Document`]; `add_html` appends it only when the whole page was valid.
//! Every error is `line N: ...` and names the element, attribute, property or value.
//!
//! # How a block is found
//!
//! The content of a block container (`body`, `div`, `blockquote`, `p`, `h1` to `h6`, `pre`, `li`) is a flow of
//! *tokens*: text, `<br>`, the inline elements `a b strong i em span label`, and *atomic* items (`img`, inline
//! `svg`, `input`, `select`, `textarea`). Block-level children end the run. The run is cut into segments at the
//! atomic items; a segment with text is one paragraph, one text block, in one font. An inline element is accepted
//! only if it wraps **all** the text of every segment it touches, so `<p><b>Total</b></p>` is a bold paragraph and
//! `<p>a <b>b</b></p>` is rejected with the advice to split the paragraph: a text block has one font and no
//! inline runs. A link wraps exactly one block. Nested wrappers compose (`<a><b>x</b></a>`).
//!
//! # Choices the note leaves open
//!
//! * The default text size is 12 pt (16 px, the browser default); a bare `<p>` is Helvetica 12.
//! * An image's natural width is its pixel width times 0.75 (a CSS px), at most the text width. An attribute
//!   `width="200"` is 200 px. `width` and `height` together must keep the aspect ratio (5 % tolerance for
//!   rounded attributes); one alone fixes the other.
//! * Nested list items are indented with four no-break spaces per level: `wrap` drops the leading white space
//!   of a line, and a no-break space is the only space it keeps. `<pre>` keeps spaces the same way.
//! * A text-like markup the engine cannot draw is rejected, never ignored.
//! * `<i>`, `<em>`, `<cite>`, `<var>`, `<dfn>` (and `font-style: italic | oblique`) pick the italic face of the
//!   block's family (the oblique one for Helvetica and Courier); tables ignore the slant. `<u>`, `<ins>`, `<s>`,
//!   `<strike>`, `<del>`, `text-align`, `align` on `p`, `div` and `h1` to `h6`, `<center>`, `color`,
//!   `letter-spacing` and `line-height` style the whole block through [`Document::style_last`].

use super::css::{self, Display, LineHeight, Sheet, Spacing, Style};
use super::tokenize::{self, Kind, Node, Tree, ROOT};
use crate::{check_anchor_name, check_language, check_meta_text, Align, Block, Document, Error, Family, Field, FieldKind, Font, FontId, FontRef, HtmlOptions, Image, Link, Svg, Table, TextStyle};
use crate::snippet::short;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, String>;

/// The size of text with no `font-size`: 16 px.
pub(super) const DEFAULT_SIZE: f32 = 12.0;
/// Points per CSS pixel.
const PX: f32 = 0.75;
const NBSP: char = '\u{a0}';
/// No-break spaces per level of list nesting.
const INDENT: usize = 4;
const FIELD_W: f32 = 200.0;
const FIELD_H: f32 = 20.0;
const AREA_H: f32 = 80.0;
const BOX: f32 = 14.0;
/// Largest number of raw text bytes read from a label for a tooltip (the tooltip limit is far smaller).
const LABEL_SCAN: usize = 4096;
/// Most bytes in the text of one paragraph after `pre` expansion of tabs and spaces.
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// `<hr>`: a 0.5 pt grey rule, `w` pt wide (the width of the text), drawn at its natural size.
fn hr_svg(w: f32) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"1\" viewBox=\"0 0 {w} 1\">\
<line x1=\"0\" y1=\"0.5\" x2=\"{w}\" y2=\"0.5\" stroke=\"#808080\" stroke-width=\"0.5\"/></svg>"
    )
}
/// Browser defaults the base sheet [`css::UA_CSS`] does not have: `<b>` and `<strong>` are bold.
const UA_INLINE: &str = "b { font-weight: bold }\nstrong { font-weight: bold }\n\
i { font-style: italic }\nem { font-style: italic }\ncite { font-style: italic }\nvar { font-style: italic }\ndfn { font-style: italic }\n\
u { text-decoration: underline }\nins { text-decoration: underline }\n\
s { text-decoration: line-through }\nstrike { text-decoration: line-through }\ndel { text-decoration: line-through }\n\
center { text-align: center }\n";

/// The result of a conversion: the blocks and side lists in a scratch document (indices from 0) and the metadata
/// the page offers.
pub(crate) struct Output {
    pub doc: Document,
    pub title: Option<String>,
    pub language: Option<String>,
}

/// Converts `tree` for `target`. Reads only the font names and, for a heading that gets a bookmark, the last bookmark
/// of `target`.
pub(crate) fn convert(target: &Document, tree: &Tree, options: &HtmlOptions) -> R<Output> {
    let mut sheet = Sheet::default();
    sheet.add(css::UA_CSS, 1)?;
    sheet.add(UA_INLINE, 1)?;
    let mut c = Conv {
        tree,
        names: &target.font_names,
        sheet,
        doc: Document::new(),
        bookmarks: options.bookmarks,
        target_blocks: &target.blocks,
        prev_level: None,
        ids: HashSet::new(),
        pending: Vec::new(),
        label_for: HashMap::new(),
        control_ids: HashSet::new(),
        label_text: HashMap::new(),
        depth: 0,
        prefix: None,
        title: None,
        title_seen: false,
        language: None,
        hr: None,
        text_w: target.page.text_w(),
        text_h: target.page.text_h(),
        max_size: target.page.max_text_size(),
        image_left: target.image_room(),
        svg_held: target.svg_held,
    };
    c.prepass()?;
    c.flow(ROOT, &Style::default(), &Flow::flow(1))?;
    c.anchors();
    Ok(Output { doc: c.doc, title: c.title, language: c.language })
}

fn err<T>(line: u32, msg: impl std::fmt::Display) -> R<T> {
    Err(format!("line {line}: {msg}"))
}

/// A core error raised by a call the converter made for the element on `line`.
fn core(line: u32, what: &str, e: Error) -> String {
    format!("line {line}: {what}: {e}")
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn blank(s: &str) -> bool {
    s.chars().all(is_ws)
}

/// The attributes each element takes besides `id`, `class` and `style`.
fn allowed_attrs(name: &str) -> &'static [&'static str] {
    match name {
        "html" => &["lang"],
        "meta" => &["charset"],
        "style" => &["type"],
        "a" => &["href"],
        "label" => &["for"],
        "img" => &["src", "alt", "width", "height"],
        "table" | "th" | "td" => &["width"],
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => &["align"],
        "input" => &["type", "name", "value", "checked", "required", "readonly", "title"],
        "textarea" | "select" => &["name", "required", "readonly", "title"],
        "option" => &["value", "selected"],
        _ => &[],
    }
}

fn check_attrs(n: &Node) -> R<()> {
    const KNOWN: [&str; 49] = [
        "html", "head", "body", "title", "meta", "style", "div", "blockquote", "b", "strong", "i", "em", "span", "p", "h1", "h2", "h3", "h4", "h5", "h6", "pre",
        "ul", "ol", "li", "hr", "table", "thead", "tbody", "tr", "th", "td", "a", "label", "br", "img", "input", "select", "textarea", "option", "svg",
        "u", "ins", "s", "strike", "del", "var", "cite", "dfn", "center",
    ];
    // An element outside the subset is refused by name when it is reached, not for its attributes.
    if !KNOWN.contains(&n.name.as_str()) {
        return Ok(());
    }
    let allowed = allowed_attrs(&n.name);
    for (a, _) in &n.attrs {
        if matches!(a.as_str(), "id" | "class" | "style") || allowed.contains(&a.as_str()) {
            continue;
        }
        let hint = match a.as_str() {
            "colspan" | "rowspan" => " (pdfgen tables have no spanning cells)",
            "title" => " (only a form control takes a title, which becomes its tooltip)",
            "lang" => " (only <html lang> is read)",
            "align" | "valign" | "bgcolor" | "border" | "color" | "face" | "size" | "cellpadding" | "cellspacing" | "height" | "width" => {
                " (presentational attributes are not supported, except align on p, div and h1 to h6; style it with CSS where pdfgen has the property)"
            }
            a if a.starts_with("on") => " (scripts never run)",
            _ => "",
        };
        return err(n.line, format!("attribute `{a}` of <{}> is not supported{hint}", n.name));
    }
    Ok(())
}

/// Why an element is outside the subset.
fn unsupported(name: &str) -> String {
    let why = match name {
        "form" => "forms are not supported (pdfgen writes no submit action); put the controls directly in the page",
        "button" => "buttons are not supported (pdfgen writes no actions or scripts)",
        "iframe" | "object" | "embed" | "video" | "audio" | "canvas" | "source" | "track" | "picture" | "map" | "area" => {
            "embedded and external content is not supported"
        }
        "link" => "external stylesheets are not loaded (pdfgen never reads files or the network); put the CSS in a <style> element",
        "base" => "a base URL has no use: nothing is loaded",
        "script" | "template" | "noscript" => "scripts and templates are not supported",
        "section" | "article" | "header" | "footer" | "nav" | "main" | "aside" | "figure" | "figcaption" | "address" | "fieldset" | "legend"
        | "details" | "summary" | "dl" | "dt" | "dd" => "use <div>, <p> or <ul> instead",
        "small" | "big" | "sub" | "sup" | "mark" | "code" | "kbd" | "samp" | "abbr" | "q" | "time" | "font" | "tt" => {
            "inline formatting other than <b>, <strong>, <i>, <em>, <cite>, <var>, <dfn>, <u>, <ins>, <s>, <strike>, <del> and <span> is not supported; use <span> with font-size, font-weight, font-family, font-style, color or text-decoration around a whole paragraph"
        }
        "optgroup" | "datalist" => "a drop-down holds <option> elements only",
        _ => "it is not part of the supported subset (see docs/design/html-css.md)",
    };
    format!("<{name}> is not supported: {why}")
}

/// Whether a property that does not inherit is set on an element that cannot use it.
fn applies(n: &Node, st: &Style, width: bool, height: bool, brk: bool) -> R<()> {
    if st.width.is_some() && !width {
        return err(n.line, format!("`width` does not apply to <{}> (it sizes img, svg, table, th, td and form controls)", n.name));
    }
    if st.height.is_some() && !height {
        return err(n.line, format!("`height` does not apply to <{}> (it sizes img, svg and form controls)", n.name));
    }
    if (st.break_before == Some(true) || st.break_after == Some(true)) && !brk {
        return err(n.line, format!("a page break cannot be set on <{}>: it is not a block", n.name));
    }
    Ok(())
}

/// A `width` or `height` attribute: a plain number of CSS pixels, as points.
fn attr_len(n: &Node, name: &str) -> R<Option<f32>> {
    let Some(v) = n.attr(name) else { return Ok(None) };
    let t = v.trim_matches(is_ws);
    let plain = !t.is_empty() && t.as_bytes()[0].is_ascii_digit() && t.bytes().all(|b| b.is_ascii_digit() || b == b'.') && t.matches('.').count() <= 1;
    if !plain {
        let why = if t.ends_with('%') { "percentages are not supported" } else { "use a plain number of pixels" };
        return err(n.line, format!("attribute {name}=\"{}\" of <{}> is not valid: {why}", short(t), n.name));
    }
    let pt = t.parse::<f32>().map_or(f32::NAN, |v| v * PX);
    if !(pt > 0.0 && pt <= 14400.0) {
        return err(n.line, format!("attribute {name}=\"{t}\" of <{}> is out of range (above 0 and at most 19200 px)", n.name));
    }
    Ok(Some(pt))
}

/// `display` on a part of a list, table or drop-down: only `none` means anything there.
fn no_display(n: &Node, st: &Style) -> R<()> {
    match st.display {
        Some(Display::Block) | Some(Display::Inline) => {
            let v = if st.display == Some(Display::Block) { "block" } else { "inline" };
            err(n.line, format!("display: {v} is not supported on <{}>; only display: none is, on a part of a list, table or drop-down", n.name))
        }
        _ => Ok(()),
    }
}

/// A boolean attribute: absent, empty or its own name.
fn flag(n: &Node, name: &str) -> R<bool> {
    match n.attr(name) {
        None => Ok(false),
        Some(v) if v.is_empty() || v.eq_ignore_ascii_case(name) => Ok(true),
        Some(v) => err(n.line, format!("attribute {name}=\"{}\" of <{}> is not valid: write {name} alone", short(v), n.name)),
    }
}

/// What a child of a container is.
enum Class {
    Skip,
    Inline,
    Atomic,
    Block,
}

fn classify(n: &Node, st: &Style) -> Class {
    if st.display == Some(Display::Hidden) {
        return Class::Skip;
    }
    match n.kind {
        Kind::Svg => Class::Atomic,
        _ => match n.name.as_str() {
            "style" => Class::Skip,
            "br" | "a" | "label" => Class::Inline,
            "b" | "strong" | "i" | "em" | "span" | "u" | "ins" | "s" | "strike" | "del" | "var" | "cite" | "dfn" => {
                if st.display == Some(Display::Block) {
                    Class::Block
                } else {
                    Class::Inline
                }
            }
            "img" | "input" | "select" | "textarea" => Class::Atomic,
            _ => Class::Block,
        },
    }
}

/// How the content of a container is read.
#[derive(Clone, Copy)]
struct Flow {
    /// `h1` to `h6`: the level.
    heading: Option<u8>,
    /// `pre`: spaces and line breaks are kept.
    pre: bool,
    /// Block-level children are allowed.
    blocks: bool,
    /// `img`, `svg` and form controls are allowed.
    atomics: bool,
    /// The line of the container, for errors that have no better one.
    line: u32,
}

impl Flow {
    fn flow(line: u32) -> Flow {
        Flow { heading: None, pre: false, blocks: true, atomics: true, line }
    }
    fn para(line: u32) -> Flow {
        Flow { blocks: false, ..Flow::flow(line) }
    }
}

enum Tok<'a> {
    Text(&'a str),
    Br,
    /// An `id` of an inline element: an anchor before the next block.
    Id(&'a str),
    Open(usize),
    Close,
    Atomic { node: usize, style: Style, label: Option<usize> },
}

/// An inline element of a run.
struct Wrapper<'a> {
    node: usize,
    style: Style,
    href: Option<&'a str>,
    /// Token positions of its start and end.
    open: usize,
    close: usize,
    /// The segment its link covers (`usize::MAX`: none yet).
    seg: usize,
}

#[derive(Default)]
struct Run<'a> {
    toks: Vec<Tok<'a>>,
    wrappers: Vec<Wrapper<'a>>,
}

#[derive(Clone, Copy)]
struct Ctx {
    label: Option<usize>,
    link: bool,
}

/// A piece of the text of a block.
enum Piece<'t> {
    Text(&'t str),
    Br,
}

/// The text of a paragraph or cell: white space collapsed, each line trimmed, trailing blank lines dropped.
fn assemble<'t>(pieces: impl Iterator<Item = Piece<'t>>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for p in pieces {
        match p {
            Piece::Text(t) => cur.push_str(t),
            Piece::Br => lines.push(std::mem::take(&mut cur)),
        }
    }
    lines.push(cur);
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(tokenize::collapse_ws(l).trim_matches(is_ws));
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// The text of a `pre` paragraph: kept, with tabs expanded and spaces made no-break where `wrap` would drop them.
/// Fails if the expansion passes [`MAX_TEXT_BYTES`].
fn assemble_pre<'t>(pieces: impl Iterator<Item = Piece<'t>>, line: u32) -> R<String> {
    let mut s = String::new();
    for p in pieces {
        match p {
            Piece::Text(t) => s.push_str(t),
            Piece::Br => s.push('\n'),
        }
    }
    pre_text(&s, line)
}

/// Appends `src` to `dst` without letting `dst` pass `cap` bytes, cutting `src` at a char boundary.
fn push_capped(dst: &mut String, src: &str, cap: usize) {
    let room = cap.saturating_sub(dst.len());
    let mut end = room.min(src.len());
    while !src.is_char_boundary(end) {
        end -= 1;
    }
    dst.push_str(&src[..end]);
}

fn pre_text(s: &str, line: u32) -> R<String> {
    let s = s.strip_prefix('\n').unwrap_or(s);
    let too_long = || -> R<String> {
        err(line, format!("the text of a <pre> is more than {MAX_TEXT_BYTES} bytes after tabs and spaces are expanded"))
    };
    let mut out = String::with_capacity(s.len().min(MAX_TEXT_BYTES));
    for (i, text_line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let text_line = text_line.trim_end_matches([' ', '\t', '\x0c']);
        let (mut col, mut run, mut started) = (0usize, 0usize, false);
        for ch in text_line.chars() {
            let width = match ch {
                '\t' => 8 - col % 8,
                _ => 1,
            };
            if ch == ' ' || ch == '\t' || ch == '\x0c' {
                run += width;
                col += width;
                continue;
            }
            if run > 0 {
                // `wrap` drops a space at the start of a line and joins the others, so all but the last of a run
                // (every one at the start) are no-break spaces.
                if out.len() + run * NBSP.len_utf8() > MAX_TEXT_BYTES {
                    return too_long();
                }
                let hard = if started { run - 1 } else { run };
                out.extend(std::iter::repeat(NBSP).take(hard));
                if run > hard {
                    out.push(' ');
                }
                run = 0;
            }
            out.push(ch);
            started = true;
            col += 1;
        }
        if out.len() > MAX_TEXT_BYTES {
            return too_long();
        }
    }
    out.truncate(out.trim_end_matches('\n').len());
    Ok(out)
}

/// `src` without a case-insensitive `prefix`, if it has it.
fn strip_prefix_ci<'s>(s: &'s str, prefix: &str) -> Option<&'s str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

/// Standard base64 (RFC 4648) with optional padding; white space is skipped. The output is at most three
/// quarters of the input.
fn base64(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut acc, mut bits, mut n, mut pad) = (0u32, 0u32, 0usize, 0usize);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                pad += 1;
                continue;
            }
            b' ' | b'\t' | b'\n' | b'\r' | 0x0c => continue,
            _ => return Err(format!("the byte 0x{b:02X} is not base64")),
        };
        if pad > 0 {
            return Err("base64 data continues after the = padding".into());
        }
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        n += 1;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if n % 4 == 1 {
        return Err("the base64 data has an impossible length".into());
    }
    if pad > 0 && pad != (4 - n % 4) % 4 {
        return Err("the base64 padding does not fit the data".into());
    }
    if acc != 0 {
        return Err("the base64 data has non-zero trailing bits".into());
    }
    Ok(out)
}

fn percent_decode(s: &str) -> Result<Vec<u8>, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
            match (hex(b.get(i + 1)), hex(b.get(i + 2))) {
                (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                _ => return Err("a % in the data is not followed by two hex digits".into()),
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(out)
}

enum Pic {
    Jpeg(Vec<u8>),
    Png(Vec<u8>),
    Svg(Vec<u8>),
}

/// The bytes of an `<img src>`: `data:image/jpeg;base64,...`, `data:image/png;base64,...` or `data:image/svg+xml`.
fn decode_src(src: &str, line: u32) -> R<Pic> {
    let src = src.trim_matches(is_ws);
    let Some(rest) = strip_prefix_ci(src, "data:") else {
        return err(
            line,
            format!(
                "<img src=\"{}\"> is not a data: URI; pdfgen reads only images embedded in the page and never opens files or the network (use data:image/jpeg;base64,..., data:image/png;base64,... or data:image/svg+xml)",
                short(src)
            ),
        );
    };
    let Some((meta, data)) = rest.split_once(',') else {
        return err(line, "<img src> data: URI has no comma before its data");
    };
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let mut b64 = false;
    for p in parts {
        let p = p.trim().to_ascii_lowercase();
        match p.as_str() {
            "base64" => b64 = true,
            "charset=utf-8" => {}
            _ => return err(line, format!("<img src> data: URI parameter `{}` is not supported (base64 and charset=utf-8 are)", short(&p))),
        }
    }
    let bad = |e: String| err(line, format!("<img src> data: URI: {e}"));
    match mime.as_str() {
        "image/jpeg" | "image/png" => {
            if !b64 {
                return err(line, format!("<img src> data:{mime} must be base64 (data:{mime};base64,...)"));
            }
            base64(data).map(|b| if mime == "image/png" { Pic::Png(b) } else { Pic::Jpeg(b) }).or_else(bad)
        }
        "image/svg+xml" => if b64 { base64(data) } else { percent_decode(data) }.map(Pic::Svg).or_else(bad),
        "" => err(line, "<img src> data: URI has no media type; use image/jpeg, image/png or image/svg+xml"),
        other => err(
            line,
            format!("<img src> media type `{}` is not supported: an <img> needs a JPEG (data:image/jpeg;base64,...), a PNG (data:image/png;base64,...) or an SVG (data:image/svg+xml); GIF and other formats are not embedded", short(other)),
        ),
    }
}

/// The root start tag of an SVG fragment with its `style` attribute blanked (kept as spaces and line breaks, so
/// line numbers stay): in HTML it is CSS (`width`, `height`) for the adapter, not an SVG presentation attribute.
fn without_style_attr(frag: &str) -> Cow<'_, str> {
    let b = frag.as_bytes();
    let mut i = 4.min(b.len());
    let mut cut = None;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' || b[i] == b'/' {
            break;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = &b[start..i];
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b'=' {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && matches!(b[j], b'"' | b'\'') {
                let q = b[j];
                j += 1;
                while j < b.len() && b[j] != q {
                    j += 1;
                }
                j = (j + 1).min(b.len());
            } else {
                while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                    j += 1;
                }
            }
            i = j;
        }
        if name.eq_ignore_ascii_case(b"style") {
            cut = Some((start, i));
            break;
        }
    }
    let Some((s, e)) = cut else { return Cow::Borrowed(frag) };
    let mut v = b.to_vec();
    for c in &mut v[s..e] {
        if *c != b'\n' {
            *c = b' ';
        }
    }
    // Only bytes inside one attribute were replaced, each by a one-byte space, so this is valid UTF-8.
    Cow::Owned(String::from_utf8(v).unwrap_or_else(|_| frag.to_string()))
}

/// An SVG error with its line moved from the fragment to the page.
fn svg_error(base: u32, what: &str, e: Error) -> String {
    let msg = match e {
        Error::BadSvg(m) => m,
        other => other.to_string(),
    };
    if let Some(rest) = msg.strip_prefix("line ") {
        if let Some((n, tail)) = rest.split_once(':') {
            if let Ok(k) = n.trim().parse::<u32>() {
                return format!("line {}: {what}:{tail}", base.saturating_add(k.saturating_sub(1)));
            }
        }
    }
    format!("line {base}: {what}: {msg}")
}

struct Conv<'a> {
    tree: &'a Tree,
    names: &'a [(String, FontId)],
    sheet: Sheet,
    doc: Document,
    bookmarks: bool,
    /// The blocks the document already holds, searched for the level of its last bookmark at the first heading that
    /// gets one. Not searched before: a call whose page has no such heading would otherwise read every block, and a
    /// caller that adds a fragment per call would pay for all the blocks of the document each time.
    target_blocks: &'a [Block],
    /// The level of the last bookmark of the document, for the level fix-up; `None` until it is looked up.
    prev_level: Option<u8>,
    ids: HashSet<&'a str>,
    /// Anchors waiting for the next block.
    pending: Vec<String>,
    /// `label for=` target id to the label node (the first one).
    label_for: HashMap<&'a str, usize>,
    control_ids: HashSet<&'a str>,
    label_text: HashMap<usize, String>,
    /// List nesting; the list item prefix waiting for the first paragraph of the item.
    depth: usize,
    prefix: Option<String>,
    title: Option<String>,
    title_seen: bool,
    language: Option<String>,
    hr: Option<Svg>,
    /// The text width of the page: what an image, a rule and a table get by default.
    text_w: f32,
    /// The height of the text area, which no line of text may pass.
    text_h: f32,
    /// The largest text size the page can lay out.
    max_size: f32,
    /// Bytes of image data the document can still hold: `max_content_bytes` less the images it has and the
    /// ones this page has added. A PNG that would decode to more is refused.
    image_left: usize,
    /// What the SVGs of the document and of this page so far hold. An SVG that would pass the document-wide SVG
    /// limits is refused, as a PNG is that passes `image_left`.
    svg_held: crate::svg::SvgHeld,
}

impl<'a> Conv<'a> {
    /// Adds every `<style>` to the sheet (they apply to the whole page, wherever they are) and finds the labels.
    fn prepass(&mut self) -> R<()> {
        let tree = self.tree;
        for n in &tree.nodes {
            if n.kind != Kind::Element {
                continue;
            }
            match n.name.as_str() {
                "style" => {
                    check_attrs(n)?;
                    if let Some(t) = n.attr("type") {
                        if !t.trim().eq_ignore_ascii_case("text/css") {
                            return err(n.line, format!("<style type=\"{}\"> is not supported; only text/css", short(t)));
                        }
                    }
                    for &c in &n.children {
                        let t = &tree.nodes[c];
                        self.sheet.add(&t.text, t.line)?;
                    }
                }
                "input" | "select" | "textarea" => {
                    if let Some(id) = n.attr("id") {
                        self.control_ids.insert(id);
                    }
                }
                _ => {}
            }
        }
        for (i, n) in tree.nodes.iter().enumerate() {
            if n.kind == Kind::Element && n.name == "label" {
                if let Some(f) = n.attr("for") {
                    if !self.control_ids.contains(f) {
                        return err(n.line, format!("<label for=\"{}\"> names no <input>, <select> or <textarea> of this page", short(f)));
                    }
                    self.label_for.entry(f).or_insert(i);
                }
            }
        }
        Ok(())
    }

    /// The computed style of an element, after checking its attributes.
    fn element(&self, idx: usize, parent: &Style) -> R<Style> {
        let n = &self.tree.nodes[idx];
        if n.kind == Kind::Element {
            check_attrs(n)?;
        }
        let inline = match n.attr("style") {
            Some(t) => Some(css::parse_inline(t, n.line)?),
            None => None,
        };
        // `align` is a presentational hint: it counts below every rule.
        let hint = match n.attr("align") {
            Some(v) if n.kind == Kind::Element => {
                let text_align = match v.trim_matches(is_ws).to_ascii_lowercase().as_str() {
                    "left" => Align::Left,
                    "center" => Align::Center,
                    "right" => Align::Right,
                    "justify" => Align::Justify,
                    _ => return err(n.line, format!("attribute align=\"{}\" of <{}> is not valid (use left, center, right or justify)", short(v), n.name)),
                };
                Some(Style { text_align: Some(text_align), ..Style::default() })
            }
            _ => None,
        };
        let classes: Vec<&str> = n.classes().collect();
        Ok(self.sheet.computed_with(&n.name, &classes, n.attr("id"), inline.as_ref(), parent, hint.as_ref()))
    }

    /// Checks the `id` of an element and returns it (the page's ids are unique anchors).
    fn register_id(&mut self, idx: usize) -> R<Option<&'a str>> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        let Some(id) = n.attr("id") else { return Ok(None) };
        check_anchor_name(id).map_err(|e| core(n.line, &format!("<{} id>", n.name), e))?;
        if !self.ids.insert(id) {
            return err(n.line, format!("id \"{id}\" is used twice; an id becomes an anchor and must be unique"));
        }
        Ok(Some(id))
    }

    /// An anchor before the next block, for the `id` of `idx`.
    fn id(&mut self, idx: usize) -> R<()> {
        if let Some(id) = self.register_id(idx)? {
            self.pending.push(id.to_string());
        }
        Ok(())
    }

    /// Adds the anchors waiting for a block.
    fn anchors(&mut self) {
        for id in std::mem::take(&mut self.pending) {
            self.doc.add_anchor(&id);
        }
    }

    /// The start of a block element: a page break if asked, then its anchor.
    fn open(&mut self, idx: usize, st: &Style) -> R<()> {
        if st.break_before == Some(true) {
            self.doc.add_page_break();
        }
        self.id(idx)
    }

    fn close(&mut self, st: &Style) {
        if st.break_after == Some(true) {
            self.doc.add_page_break();
        }
    }

    // ----- fonts ---------------------------------------------------------------------------------------------

    fn named(&self, key: &str) -> Option<FontId> {
        self.names.iter().find(|(k, _)| k == key).map(|(_, f)| *f)
    }

    /// The face of `font-family` name `name`, if the document knows it.
    fn lookup(&self, name: &str, bold: bool, italic: bool, line: u32) -> R<Option<FontRef>> {
        let key = super::normalise_name(name);
        if let Some(id) = self.named(&key) {
            if !bold || key.ends_with(" bold") {
                return Ok(Some(FontRef::Custom(id)));
            }
            return match self.named(&format!("{key} bold")) {
                Some(b) => Ok(Some(FontRef::Custom(b))),
                None => err(
                    line,
                    format!("font-family `{name}` is used in bold but has no bold face; register one as \"{name} Bold\" with name_font, or use font-weight: normal"),
                ),
            };
        }
        let family = match key.as_str() {
            "helvetica" | "arial" | "sans-serif" => Family::Sans,
            "courier" | "courier new" | "monospace" => Family::Mono,
            "times" | "times new roman" | "georgia" | "serif" => Family::Serif,
            _ => return Ok(None),
        };
        Ok(Some(FontRef::Standard(Font::of_family(family, bold, italic))))
    }

    /// The face of a text block: the first name of `font-family` the document knows. A face added with `name_font`
    /// has no italic: `italic` only picks among the built-in ones.
    fn face(&self, st: &Style, italic: bool, line: u32) -> R<FontRef> {
        let bold = st.bold.unwrap_or(false);
        let Some(list) = &st.font_family else {
            return Ok(FontRef::Standard(Font::of_family(Family::Sans, bold, italic)));
        };
        for name in list.iter() {
            if let Some(f) = self.lookup(name, bold, italic, line)? {
                return Ok(f);
            }
        }
        err(
            line,
            format!(
                "font-family `{}` has no name this document knows; register a font with name_font, or use Helvetica, Arial, sans-serif, Courier, Courier New, monospace, Times, Times New Roman, Georgia or serif",
                list.join(", ")
            ),
        )
    }

    /// The [`TextStyle`] of a block of `size` pt whose computed style is `st`: what the core's `style_last` takes.
    /// Out-of-range spacing and line height are clamped, never refused.
    fn text_style(&self, st: &Style, size: f32) -> TextStyle {
        let decoration = st.decoration.unwrap_or(0);
        let letter_spacing = match st.letter_spacing {
            Some(Spacing::Pt(p)) => p,
            Some(Spacing::Em(e)) => e * size,
            None => 0.0,
        };
        // A line may not be taller than the text area (`max_size` keeps `size * 1.2` inside it).
        let fit = |f: f32| f.clamp(TextStyle::MIN_LINE_HEIGHT, TextStyle::MAX_LINE_HEIGHT).min(self.text_h / size);
        let line_height = match st.line_height {
            None | Some(LineHeight::Normal) => 0.0,
            Some(LineHeight::Factor(f)) | Some(LineHeight::Em(f)) => fit(f),
            Some(LineHeight::Pt(p)) => fit(p / size),
        };
        TextStyle {
            align: st.text_align.unwrap_or(Align::Left),
            color: st.color.unwrap_or(0),
            underline: decoration & css::UNDERLINE != 0,
            strike: decoration & css::STRIKE != 0,
            letter_spacing: letter_spacing.clamp(TextStyle::MIN_LETTER_SPACING, TextStyle::MAX_LETTER_SPACING),
            line_height,
        }
    }

    // ----- flow ----------------------------------------------------------------------------------------------

    /// Converts the children of a container.
    fn flow(&mut self, parent: usize, st: &Style, fl: &Flow) -> R<()> {
        let tree = self.tree;
        let mut run = Run::default();
        for &c in &tree.nodes[parent].children {
            let n = &tree.nodes[c];
            if n.kind == Kind::Text {
                run.toks.push(Tok::Text(&n.text));
                continue;
            }
            let cst = self.element(c, st)?;
            match classify(n, &cst) {
                Class::Skip => {}
                Class::Inline | Class::Atomic => self.inline(c, cst, &mut run, fl, Ctx { label: None, link: false })?,
                Class::Block => {
                    self.flush(&mut run, st, fl)?;
                    self.block(c, &cst, fl)?;
                }
            }
        }
        self.flush(&mut run, st, fl)
    }

    /// Adds the tokens of an inline element or an atomic item to `run`.
    fn inline(&mut self, idx: usize, st: Style, run: &mut Run<'a>, fl: &Flow, ctx: Ctx) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        let name = n.name.as_str();
        if n.kind == Kind::Svg || matches!(name, "img" | "input" | "select" | "textarea") {
            if !fl.atomics {
                let container = &tree.nodes[n.parent];
                return err(n.line, format!("<{name}> cannot be inside <{}>; put it outside", container.name));
            }
            run.toks.push(Tok::Atomic { node: idx, style: st, label: ctx.label });
            return Ok(());
        }
        applies(n, &st, false, false, false)?;
        if matches!(name, "a" | "label") && st.display == Some(Display::Block) {
            return err(n.line, format!("display: block on <{name}> is not supported"));
        }
        if let Some(id) = self.register_id(idx)? {
            run.toks.push(Tok::Id(id));
        }
        if name == "br" {
            run.toks.push(Tok::Br);
            return Ok(());
        }
        let mut inner = ctx;
        let href = if name == "a" { n.attr("href").map(|h| h.trim_matches(is_ws)) } else { None };
        if href.is_some() {
            if ctx.link {
                return err(n.line, "a link inside a link is not valid");
            }
            inner.link = true;
        }
        if name == "label" {
            if ctx.label.is_some() {
                return err(n.line, "a <label> inside a <label> is not valid");
            }
            inner.label = Some(idx);
        }
        let w = run.wrappers.len();
        run.wrappers.push(Wrapper { node: idx, style: st.clone(), href, open: run.toks.len(), close: 0, seg: usize::MAX });
        run.toks.push(Tok::Open(w));
        for &c in &n.children {
            let cn = &tree.nodes[c];
            if cn.kind == Kind::Text {
                run.toks.push(Tok::Text(&cn.text));
                continue;
            }
            let cst = self.element(c, &st)?;
            match classify(cn, &cst) {
                Class::Skip => {}
                Class::Inline | Class::Atomic => self.inline(c, cst, run, fl, inner)?,
                Class::Block => {
                    return err(n.line.max(cn.line), format!("<{}> is a block and cannot be inside <{name}>; put the <{name}> inside it, around its text", cn.name));
                }
            }
        }
        run.wrappers[w].close = run.toks.len();
        run.toks.push(Tok::Close);
        Ok(())
    }

    /// Converts a run: each segment between atomic items with text becomes a text block, each atomic item its
    /// block.
    fn flush(&mut self, run: &mut Run<'a>, cst: &Style, fl: &Flow) -> R<()> {
        let toks = std::mem::take(&mut run.toks);
        let mut wr = std::mem::take(&mut run.wrappers);
        let tree = self.tree;
        let mut stack: Vec<usize> = Vec::new();
        let mut seg = 0usize;
        let mut k = 0;
        while k < toks.len() {
            if let Tok::Atomic { node, style, label } = &toks[k] {
                let mut link = None;
                for &w in &stack {
                    if let Some(h) = wr[w].href {
                        touch(&mut wr[w], seg, tree)?;
                        link = Some((h, tree.nodes[wr[w].node].line));
                    }
                }
                self.atomic(*node, style, *label, link)?;
                seg += 1;
                k += 1;
                continue;
            }
            let s = k;
            while k < toks.len() && !matches!(toks[k], Tok::Atomic { .. }) {
                k += 1;
            }
            let e = k;
            let mut first = None;
            let mut last = 0;
            for (j, t) in toks[s..e].iter().enumerate() {
                if let Tok::Text(t) = t {
                    if !blank(t) {
                        first.get_or_insert(s + j);
                        last = s + j;
                    }
                }
            }
            let mut style: Option<Style> = None;
            let mut link: Option<(&str, u32)> = None;
            // The line of what set the style of the paragraph: the innermost inline element, else the container.
            let mut line = fl.line;
            for (j, t) in toks[s..e].iter().enumerate() {
                let at = s + j;
                match t {
                    Tok::Open(w) => stack.push(*w),
                    Tok::Close => {
                        stack.pop();
                    }
                    Tok::Id(id) => self.pending.push((*id).to_string()),
                    Tok::Br | Tok::Atomic { .. } => {}
                    Tok::Text(t) => {
                        let Some(f) = first else { continue };
                        if blank(t) {
                            continue;
                        }
                        for &w in &stack {
                            if !(wr[w].open < f && wr[w].close > last) {
                                return err(tree.nodes[wr[w].node].line, partial(&tree.nodes[wr[w].node]));
                            }
                        }
                        if at == f {
                            style = Some(stack.last().map_or_else(|| cst.clone(), |&w| wr[w].style.clone()));
                            if let Some(&w) = stack.last() {
                                line = tree.nodes[wr[w].node].line;
                            }
                            for &w in stack.iter().rev() {
                                if let Some(h) = wr[w].href {
                                    touch(&mut wr[w], seg, tree)?;
                                    link = Some((h, tree.nodes[wr[w].node].line));
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(style) = style {
                let pieces = toks[s..e].iter().filter_map(|t| match t {
                    Tok::Text(t) => Some(Piece::Text(t)),
                    Tok::Br => Some(Piece::Br),
                    _ => None,
                });
                let text = if fl.pre { assemble_pre(pieces, line)? } else { assemble(pieces) };
                if !text.is_empty() {
                    self.text_block(text, &style, fl, link, line)?;
                    seg += 1;
                }
            }
        }
        Ok(())
    }

    /// One paragraph: anchors, bookmark, text, heading role, link.
    fn text_block(&mut self, mut text: String, st: &Style, fl: &Flow, link: Option<(&str, u32)>, line: u32) -> R<()> {
        if let Some(s) = st.font_size.filter(|s| *s > self.max_size) {
            return err(line, format!("font-size {s} pt is larger than the {} pt this page can hold", self.max_size));
        }
        let font = self.face(st, st.italic.unwrap_or(false), line)?;
        let size = st.font_size.unwrap_or(DEFAULT_SIZE);
        self.anchors();
        if let (Some(level), true) = (fl.heading, self.bookmarks) {
            let prev = *self.prev_level.get_or_insert_with(|| {
                self.target_blocks.iter().rev().find_map(|b| if let Block::Bookmark { level, .. } = b { Some(*level) } else { None }).unwrap_or(0)
            });
            let lvl = level.min(prev.saturating_add(1));
            self.prev_level = Some(lvl);
            self.doc.add_bookmark(&text.replace('\n', " "), lvl);
        }
        if self.depth > 0 {
            let mut lead = String::new();
            lead.extend(std::iter::repeat(NBSP).take((self.depth - 1) * INDENT));
            if let Some(p) = self.prefix.take() {
                lead.push_str(&p);
            }
            if !lead.is_empty() {
                text.insert_str(0, &lead);
            }
        }
        // The text moves into the block; nothing is copied.
        self.doc.add(match font {
            FontRef::Standard(font) => Block::Text { text, font, size },
            FontRef::Custom(font) => Block::FontText { text, font, size },
        });
        if let Some(level) = fl.heading {
            self.doc.heading_last(level).map_err(|e| core(line, "heading", e))?;
        }
        let style = self.text_style(st, size);
        if style != TextStyle::default() {
            self.doc.style_last(style).map_err(|e| core(line, "text style", e))?;
        }
        self.link(link)
    }

    fn link(&mut self, link: Option<(&str, u32)>) -> R<()> {
        if let Some((href, line)) = link {
            let l = match href.strip_prefix('#') {
                Some(id) => Link::Anchor(id.to_string()),
                None => Link::Uri(href.to_string()),
            };
            self.doc.link_last(l).map_err(|e| core(line, &format!("<a href=\"{}\">", short(href)), e))?;
        }
        Ok(())
    }

    // ----- blocks --------------------------------------------------------------------------------------------

    fn block(&mut self, idx: usize, st: &Style, fl: &Flow) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        let name = n.name.as_str();
        let structural = matches!(name, "html" | "head" | "body");
        if st.display == Some(Display::Inline) {
            return err(n.line, format!("display: inline on <{name}> is not supported: pdfgen has no horizontal layout"));
        }
        let known = structural
            || matches!(
                name,
                "div" | "blockquote" | "b" | "strong" | "i" | "em" | "span" | "center" | "u" | "ins" | "s" | "strike" | "del" | "var" | "cite" | "dfn" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "ul" | "ol" | "hr" | "table"
            );
        if known && !structural && !fl.blocks {
            let container = &tree.nodes[n.parent];
            return err(n.line, format!("<{name}> cannot be inside <{}>; close the <{}> first", container.name, container.name));
        }
        let inside = |ok_parent: &dyn Fn(&Node) -> bool| ok_parent(&tree.nodes[n.parent]);
        match name {
            "div" | "blockquote" | "b" | "strong" | "i" | "em" | "span" | "center" | "u" | "ins" | "s" | "strike" | "del" | "var" | "cite" | "dfn" => {
                self.container(idx, st, Flow::flow(n.line))
            }
            "p" => self.container(idx, st, Flow::para(n.line)),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = n.name.as_bytes()[1] - b'0';
                self.container(idx, st, Flow { heading: Some(level), atomics: false, ..Flow::para(n.line) })
            }
            "pre" => self.container(idx, st, Flow { pre: true, atomics: false, ..Flow::para(n.line) }),
            "ul" | "ol" => self.list(idx, st, name == "ol"),
            "hr" => self.hr(idx, st),
            "table" => self.table(idx, st),
            "body" => {
                if !inside(&|p| p.kind == Kind::Document || p.name == "html") {
                    return err(n.line, "<body> is only valid at the top of the page or inside <html>");
                }
                self.container(idx, st, Flow::flow(n.line))
            }
            "html" => {
                if n.parent != ROOT {
                    return err(n.line, "<html> is only valid at the top of the page");
                }
                self.html(idx, st)
            }
            "head" => {
                if !inside(&|p| p.kind == Kind::Document || p.name == "html") {
                    return err(n.line, "<head> is only valid at the top of the page or inside <html>");
                }
                self.head(idx)
            }
            "li" => err(n.line, "<li> must be inside <ul> or <ol>"),
            "thead" | "tbody" | "tfoot" | "tr" | "th" | "td" | "caption" | "colgroup" | "col" => {
                err(n.line, format!("<{name}> must be inside <table>"))
            }
            "title" | "meta" => err(n.line, format!("<{name}> is only valid inside <head>")),
            _ => err(n.line, unsupported(name)),
        }
    }

    /// A container with no element-specific behaviour besides how its content is read.
    fn container(&mut self, idx: usize, st: &Style, fl: Flow) -> R<()> {
        let n = &self.tree.nodes[idx];
        applies(n, st, false, false, true)?;
        self.open(idx, st)?;
        self.flow(idx, st, &fl)?;
        self.close(st);
        Ok(())
    }

    fn html(&mut self, idx: usize, st: &Style) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        applies(n, st, false, false, false)?;
        self.id(idx)?;
        if let Some(l) = n.attr("lang").filter(|l| !l.is_empty()) {
            check_language(l).map_err(|e| core(n.line, "<html lang>", e))?;
            self.language = Some(l.to_string());
        }
        for &c in &n.children {
            let cn = &tree.nodes[c];
            if cn.kind == Kind::Text && blank(&cn.text) {
                continue;
            }
            if cn.kind != Kind::Element {
                return err(cn.line, "text or an svg directly inside <html>; put it in <body>");
            }
            let cst = self.element(c, st)?;
            if cst.display == Some(Display::Hidden) {
                continue;
            }
            if !matches!(cn.name.as_str(), "head" | "body") {
                return err(cn.line, format!("<{}> directly inside <html>; only <head> and <body> are valid", cn.name));
            }
            self.block(c, &cst, &Flow::flow(cn.line))?;
        }
        Ok(())
    }

    /// `<head>`: the title, `meta charset` and styles (those were read before).
    fn head(&mut self, idx: usize) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        for &c in &n.children {
            let cn = &tree.nodes[c];
            if cn.kind == Kind::Text && blank(&cn.text) {
                continue;
            }
            if cn.kind != Kind::Element {
                return err(cn.line, "text or an svg inside <head>");
            }
            self.element(c, &Style::default())?;
            match cn.name.as_str() {
                "style" => {}
                "title" => {
                    if self.title_seen {
                        return err(cn.line, "a second <title>");
                    }
                    self.title_seen = true;
                    let mut pieces = Vec::new();
                    for &t in &cn.children {
                        let tn = &tree.nodes[t];
                        if tn.kind != Kind::Text {
                            return err(tn.line, "<title> holds text only");
                        }
                        pieces.push(Piece::Text(tn.text.as_str()));
                    }
                    let text = assemble(pieces.into_iter()).replace('\n', " ");
                    if !text.is_empty() {
                        check_meta_text("title", &text).map_err(|e| core(cn.line, "<title>", e))?;
                        self.title = Some(text);
                    }
                }
                "meta" => {
                    match cn.attr("charset") {
                        Some(c) if c.trim().eq_ignore_ascii_case("utf-8") => {}
                        Some(c) => return err(cn.line, format!("<meta charset=\"{}\"> is not supported; the page is UTF-8", short(c))),
                        None => return err(cn.line, "<meta> without charset is not supported (only <meta charset=\"utf-8\">)"),
                    }
                }
                other => return err(cn.line, unsupported(other)),
            }
        }
        Ok(())
    }

    fn hr(&mut self, idx: usize, st: &Style) -> R<()> {
        let n = &self.tree.nodes[idx];
        applies(n, st, false, false, true)?;
        self.open(idx, st)?;
        self.anchors();
        if self.hr.is_none() {
            self.hr = Some(Svg::parse(hr_svg(self.text_w).as_bytes()).map_err(|e| core(n.line, "<hr>", e))?);
        }
        let svg = self.hr.clone().unwrap_or_else(|| unreachable!("the rule was just parsed"));
        // A rule is an SVG block like any other, so it counts: a page of them would otherwise fill the document's
        // total with nothing that was checked.
        self.svg_held.check(&svg).map_err(|e| core(n.line, "<hr>", e))?;
        self.svg_held.add(&svg);
        self.doc.add_svg(svg, self.text_w);
        self.doc.artifact_last().map_err(|e| core(n.line, "<hr>", e))?;
        self.close(st);
        Ok(())
    }

    fn list(&mut self, idx: usize, st: &Style, ordered: bool) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        applies(n, st, false, false, true)?;
        self.open(idx, st)?;
        self.depth += 1;
        self.prefix = None;
        let mut count = 0usize;
        for &c in &n.children {
            let cn = &tree.nodes[c];
            match cn.kind {
                Kind::Text if blank(&cn.text) => continue,
                Kind::Element => {}
                _ => return err(cn.line, format!("text directly inside <{}>; wrap it in <li>", n.name)),
            }
            let cst = self.element(c, st)?;
            if cst.display == Some(Display::Hidden) || cn.name == "style" {
                continue;
            }
            if cn.name != "li" {
                return err(cn.line, format!("<{}> directly inside <{}>; only <li> is valid", cn.name, n.name));
            }
            applies(cn, &cst, false, false, true)?;
            if cst.display == Some(Display::Inline) {
                return err(cn.line, "display: inline on <li> is not supported: pdfgen has no horizontal layout");
            }
            count += 1;
            self.open(c, &cst)?;
            self.prefix = Some(if ordered { format!("{count}. ") } else { "- ".to_string() });
            self.flow(c, &cst, &Flow::flow(cn.line))?;
            self.prefix = None;
            self.close(&cst);
        }
        self.depth -= 1;
        self.close(st);
        Ok(())
    }

    // ----- tables --------------------------------------------------------------------------------------------

    fn table(&mut self, idx: usize, st: &Style) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        applies(n, st, true, false, true)?;
        let table_w = match st.width {
            Some(w) => Some(w),
            None => attr_len(n, "width")?,
        };
        self.open(idx, st)?;
        let mut header: Option<Vec<Cell>> = None;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let (mut thead, mut body) = (false, false);
        for &c in &n.children {
            let cn = &tree.nodes[c];
            match cn.kind {
                Kind::Text if blank(&cn.text) => continue,
                Kind::Element => {}
                _ => return err(cn.line, "text directly inside <table>; put it in a cell"),
            }
            let cst = self.element(c, st)?;
            if cst.display == Some(Display::Hidden) || cn.name == "style" {
                continue;
            }
            match cn.name.as_str() {
                "thead" => {
                    if thead {
                        return err(cn.line, "a second <thead>");
                    }
                    if body {
                        return err(cn.line, "<thead> after body rows; the header comes first");
                    }
                    thead = true;
                    applies(cn, &cst, false, false, false)?;
                    no_display(cn, &cst)?;
                    self.id(c)?;
                    let mut hs = self.section(c, &cst, st)?;
                    if hs.len() != 1 {
                        return err(cn.line, format!("<thead> holds {} rows; pdfgen tables have one header row", hs.len()));
                    }
                    header = hs.pop();
                }
                "tbody" => {
                    body = true;
                    applies(cn, &cst, false, false, false)?;
                    no_display(cn, &cst)?;
                    self.id(c)?;
                    rows.extend(self.section(c, &cst, st)?);
                }
                "tr" => {
                    body = true;
                    rows.push(self.row(c, &cst, st)?);
                }
                "tfoot" => return err(cn.line, "<tfoot> is not supported: pdfgen tables have a header and body rows only"),
                "caption" => return err(cn.line, "<caption> is not supported: put the caption in a paragraph before the table"),
                "colgroup" | "col" => return err(cn.line, format!("<{}> is not supported: give a column its width with `width` on its cells", cn.name)),
                other => return err(cn.line, format!("<{other}> directly inside <table>; use <thead>, <tbody> or <tr>")),
            }
        }
        if header.is_none() && rows.first().is_some_and(|r| !r.is_empty() && r.iter().all(|c| c.th)) {
            header = Some(rows.remove(0));
        }
        let columns = header.iter().chain(rows.iter()).map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return err(n.line, "<table> has no cells");
        }
        let mut widths: Vec<Option<f32>> = vec![None; columns];
        for row in header.iter().chain(rows.iter()) {
            for (i, cell) in row.iter().enumerate() {
                if let Some(w) = cell.width {
                    match widths[i] {
                        Some(prev) if (prev - w).abs() > 0.01 => {
                            return err(cell.line, format!("column {} has two widths ({prev} pt and {w} pt)", i + 1));
                        }
                        _ => widths[i] = Some(w),
                    }
                }
            }
        }
        let total = table_w.unwrap_or(self.text_w);
        let fixed: f32 = widths.iter().flatten().sum();
        let free = widths.iter().filter(|w| w.is_none()).count();
        if free == 0 {
            if table_w.is_some() && (fixed - total).abs() > 0.01 {
                return err(n.line, format!("the column widths add up to {fixed} pt but the table is {total} pt wide"));
            }
        } else if total - fixed <= 0.0 {
            return err(n.line, format!("the column widths ({fixed} pt) leave no room in the table ({total} pt)"));
        }
        let share = (total - fixed) / free.max(1) as f32;
        let column_widths: Vec<f32> = widths.iter().map(|w| w.unwrap_or(share)).collect();
        let text = |r: Vec<Cell>| r.into_iter().map(|c| c.text).collect::<Vec<_>>();
        if let Some(s) = st.font_size.filter(|s| *s > self.max_size) {
            return err(n.line, format!("font-size {s} pt is larger than the {} pt this page can hold", self.max_size));
        }
        let font = self.table_face(st, n.line)?;
        let table = Table {
            column_widths,
            header: header.map(text),
            rows: rows.into_iter().map(text).collect(),
            font_size: st.font_size.unwrap_or(DEFAULT_SIZE),
        };
        self.anchors();
        match font {
            None => self.doc.add_table(table),
            Some(f) => self.doc.add_table_with_font(table, f),
        };
        self.close(st);
        Ok(())
    }

    /// A table is set in Helvetica (header in bold) or in one added font.
    fn table_face(&self, st: &Style, line: u32) -> R<Option<FontId>> {
        if st.bold == Some(true) {
            return err(line, "a table cannot be bold as a whole: its header cells are drawn bold and its body cells regular; use font-weight: normal on the table");
        }
        match self.face(st, false, line)? {
            FontRef::Custom(f) => Ok(Some(f)),
            FontRef::Standard(Font::Helvetica) => Ok(None),
            FontRef::Standard(_) => err(line, "a table is drawn in Helvetica or an added font; Courier and Times are not available for tables"),
        }
    }

    fn section(&mut self, idx: usize, st: &Style, table: &Style) -> R<Vec<Vec<Cell>>> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        let mut rows = Vec::new();
        for &c in &n.children {
            let cn = &tree.nodes[c];
            match cn.kind {
                Kind::Text if blank(&cn.text) => continue,
                Kind::Element => {}
                _ => return err(cn.line, format!("text directly inside <{}>; put it in a cell", n.name)),
            }
            let cst = self.element(c, st)?;
            if cst.display == Some(Display::Hidden) || cn.name == "style" {
                continue;
            }
            if cn.name != "tr" {
                return err(cn.line, format!("<{}> directly inside <{}>; only <tr> is valid", cn.name, n.name));
            }
            rows.push(self.row(c, &cst, table)?);
        }
        Ok(rows)
    }

    fn row(&mut self, idx: usize, st: &Style, table: &Style) -> R<Vec<Cell>> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        applies(n, st, false, false, false)?;
        no_display(n, st)?;
        self.id(idx)?;
        let mut cells = Vec::new();
        for &c in &n.children {
            let cn = &tree.nodes[c];
            match cn.kind {
                Kind::Text if blank(&cn.text) => continue,
                Kind::Element => {}
                _ => return err(cn.line, "text directly inside <tr>; put it in a cell"),
            }
            let cst = self.element(c, st)?;
            if cst.display == Some(Display::Hidden) || cn.name == "style" {
                continue;
            }
            if !matches!(cn.name.as_str(), "td" | "th") {
                return err(cn.line, format!("<{}> directly inside <tr>; only <td> and <th> are valid", cn.name));
            }
            applies(cn, &cst, true, false, false)?;
            no_display(cn, &cst)?;
            if cst.font_size != table.font_size || cst.bold != table.bold || cst.font_family != table.font_family {
                return err(cn.line, format!("<{}> sets its own font; the cells of a table share one font, set it on the <table>", cn.name));
            }
            self.id(c)?;
            let width = match cst.width {
                Some(w) => Some(w),
                None => attr_len(cn, "width")?,
            };
            let mut pieces = Vec::new();
            for &t in &cn.children {
                let tn = &tree.nodes[t];
                match tn.kind {
                    Kind::Text => pieces.push(Piece::Text(tn.text.as_str())),
                    Kind::Element if tn.name == "br" => {
                        check_attrs(tn)?;
                        pieces.push(Piece::Br);
                    }
                    Kind::Element => {
                        return err(
                            tn.line,
                            format!("<{}> inside a table cell; a cell holds text and <br> only (pdfgen cells are plain text)", tn.name),
                        );
                    }
                    _ => return err(tn.line, "an svg inside a table cell; a cell holds text and <br> only"),
                }
            }
            cells.push(Cell { text: assemble(pieces.into_iter()), width, th: cn.name == "th", line: cn.line });
        }
        Ok(cells)
    }

    // ----- atomic items --------------------------------------------------------------------------------------

    fn atomic(&mut self, idx: usize, st: &Style, label: Option<usize>, link: Option<(&str, u32)>) -> R<()> {
        let n = &self.tree.nodes[idx];
        applies(n, st, true, true, true)?;
        if link.is_some() && !matches!(n.name.as_str(), "img" | "svg") {
            return err(n.line, format!("<{}> cannot be a link: a link covers text, an image or an svg", n.name));
        }
        self.open(idx, st)?;
        match n.name.as_str() {
            "svg" => self.svg(idx, st)?,
            "img" => self.img(idx, st)?,
            _ => self.field(idx, st, label)?,
        }
        self.link(link)?;
        self.close(st);
        Ok(())
    }

    /// The width of an image or svg of natural size `nat` (points): CSS, else the attributes, else the natural
    /// width up to the text width; one dimension alone keeps the aspect ratio.
    fn sized(n: &Node, st: &Style, attrs: bool, nat: (f32, f32), text_w: f32) -> R<f32> {
        let (aw, ah) = if attrs { (attr_len(n, "width")?, attr_len(n, "height")?) } else { (None, None) };
        let (w, h) = (st.width.or(aw), st.height.or(ah));
        let ratio = nat.0 / nat.1;
        Ok(match (w, h) {
            (Some(w), None) => w,
            (None, Some(h)) => h * ratio,
            (Some(w), Some(h)) => {
                if ((w / h) / ratio - 1.0).abs() > 0.05 {
                    return err(
                        n.line,
                        format!("<{}> width {w} pt and height {h} pt do not keep the aspect ratio of the picture ({}:{}); give one of them", n.name, nat.0, nat.1),
                    );
                }
                w
            }
            (None, None) => nat.0.min(text_w),
        })
    }

    fn svg(&mut self, idx: usize, st: &Style) -> R<()> {
        let n = &self.tree.nodes[idx];
        let text = without_style_attr(&n.text);
        let svg = Svg::parse(text.as_bytes()).map_err(|e| svg_error(n.line, "in <svg>", e))?;
        self.svg_held.check(&svg).map_err(|e| svg_error(n.line, "in <svg>", e))?;
        let width = Self::sized(n, st, false, (svg.width(), svg.height()), self.text_w)?;
        self.anchors();
        self.svg_held.add(&svg);
        self.doc.add_svg(svg, width);
        Ok(())
    }

    fn img(&mut self, idx: usize, st: &Style) -> R<()> {
        let n = &self.tree.nodes[idx];
        let Some(src) = n.attr("src") else {
            return err(n.line, "<img> has no src; give a data:image/jpeg;base64,..., data:image/png;base64,... or data:image/svg+xml URI");
        };
        match decode_src(src, n.line)? {
            Pic::Jpeg(bytes) => {
                let img = Image::jpeg(bytes).map_err(|e| core(n.line, "<img>", e))?;
                self.raster(n, st, img)?;
            }
            Pic::Png(bytes) => {
                // Refused from its header when it would decode to more than the document can still hold.
                let img = Image::png_within(&bytes, self.image_left as u64).map_err(|e| core(n.line, "<img>", e))?;
                drop(bytes);
                self.raster(n, st, img)?;
            }
            Pic::Svg(bytes) => {
                let svg = Svg::parse(&bytes).map_err(|e| core(n.line, "<img> svg data", e))?;
                self.svg_held.check(&svg).map_err(|e| core(n.line, "<img> svg data", e))?;
                let width = Self::sized(n, st, true, (svg.width(), svg.height()), self.text_w)?;
                self.anchors();
                self.svg_held.add(&svg);
                self.doc.add_svg(svg, width);
            }
        }
        match n.attr("alt") {
            None => {}
            Some("") => self.doc.artifact_last().map_err(|e| core(n.line, "<img alt=\"\">", e))?,
            Some(a) => {
                let a = tokenize::collapse_ws(a);
                let a = a.trim_matches(is_ws);
                if a.is_empty() {
                    return err(n.line, "<img alt> is blank; use alt=\"\" for a decorative image, or describe the picture");
                }
                self.doc.alt_last(a).map_err(|e| core(n.line, "<img alt>", e))?;
            }
        }
        Ok(())
    }

    /// Adds a decoded JPEG or PNG at the size the element asks for, and takes its bytes out of what the document can
    /// still hold. Image data counts toward `max_content_bytes` when the document renders, and a PNG decodes to many
    /// times its size in the page, so a page of them could otherwise make the library hold gigabytes before then:
    /// `Image::png_within` refuses one that would pass what is left.
    fn raster(&mut self, n: &Node, st: &Style, img: Image) -> R<()> {
        self.image_left = self.image_left.saturating_sub(img.data_len());
        let nat = (img.width() as f32 * PX, img.height() as f32 * PX);
        let width = Self::sized(n, st, true, nat, self.text_w)?;
        self.anchors();
        self.doc.add_image(img, width);
        Ok(())
    }

    // ----- form controls -------------------------------------------------------------------------------------

    /// The text of a label (a bounded read), for a tooltip: at most [`LABEL_SCAN`] raw bytes are read, and the
    /// result is cut to one byte over the tooltip limit, so a longer label still fails the tooltip check
    /// by size but nothing large is held or copied per control.
    fn label_text(&mut self, label: usize) -> String {
        if let Some(t) = self.label_text.get(&label) {
            return t.clone();
        }
        let tree = self.tree;
        let mut raw = String::new();
        let mut stack = vec![label];
        while let Some(i) = stack.pop() {
            let n = &tree.nodes[i];
            match n.kind {
                Kind::Text => push_capped(&mut raw, &n.text, LABEL_SCAN),
                Kind::Element if matches!(n.name.as_str(), "select" | "textarea" | "style") => {}
                Kind::Element => stack.extend(n.children.iter().rev()),
                _ => {}
            }
            if raw.len() >= LABEL_SCAN {
                break;
            }
        }
        let mut t = tokenize::collapse_ws(&raw).trim_matches(is_ws).to_string();
        let cut = (crate::MAX_TOOLTIP_BYTES + 1).min(t.len());
        t.truncate((cut..=t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len()));
        self.label_text.insert(label, t.clone());
        t
    }

    fn field(&mut self, idx: usize, st: &Style, label: Option<usize>) -> R<()> {
        let tree = self.tree;
        let n = &tree.nodes[idx];
        let line = n.line;
        let bad_attr = |a: &str, why: &str| -> R<()> {
            if n.attr(a).is_some() {
                return err(line, format!("attribute `{a}` of <{}> {why}", n.name));
            }
            Ok(())
        };
        let required = flag(n, "required")?;
        let read_only = flag(n, "readonly")?;
        let tooltip = match n.attr("title").filter(|t| !t.is_empty()) {
            Some(t) => Some(t.to_string()),
            None => {
                let l = n.attr("id").and_then(|i| self.label_for.get(i).copied()).or(label);
                l.map(|l| self.label_text(l)).filter(|t| !t.is_empty())
            }
        };
        let Some(name) = n.attr("name").or_else(|| n.attr("id")).filter(|s| !s.is_empty()) else {
            return err(line, format!("<{}> needs a name (or an id): a PDF form field is named", n.name));
        };
        let name = name.to_string();
        let (kind, width, height) = match n.name.as_str() {
            "textarea" => {
                let mut value = String::new();
                for &c in &n.children {
                    let cn = &tree.nodes[c];
                    if cn.kind != Kind::Text {
                        return err(cn.line, "<textarea> holds text only");
                    }
                    value.push_str(&cn.text);
                }
                let value = value.strip_prefix('\n').unwrap_or(&value).to_string();
                (FieldKind::Text { value, multiline: true }, st.width.unwrap_or(FIELD_W), st.height.unwrap_or(AREA_H))
            }
            "select" => {
                let mut options = Vec::new();
                let mut selected = None;
                for &c in &n.children {
                    let cn = &tree.nodes[c];
                    match cn.kind {
                        Kind::Text if blank(&cn.text) => continue,
                        Kind::Element => {}
                        _ => return err(cn.line, "<select> holds <option> elements only"),
                    }
                    let cst = self.element(c, st)?;
                    if cst.display == Some(Display::Hidden) {
                        continue;
                    }
                    if cn.name != "option" {
                        return err(cn.line, if cn.name == "optgroup" { unsupported("optgroup") } else { format!("<{}> inside <select>; only <option> is valid", cn.name) });
                    }
                    applies(cn, &cst, false, false, false)?;
                    no_display(cn, &cst)?;
                    self.id(c)?;
                    let mut pieces = Vec::new();
                    for &t in &cn.children {
                        let tn = &tree.nodes[t];
                        if tn.kind != Kind::Text {
                            return err(tn.line, "<option> holds text only");
                        }
                        pieces.push(Piece::Text(tn.text.as_str()));
                    }
                    let text = assemble(pieces.into_iter()).replace('\n', " ");
                    if let Some(v) = cn.attr("value") {
                        if v != text {
                            return err(cn.line, format!("<option value=\"{}\"> differs from its text \"{}\"; a drop-down stores the text, so make them equal", short(v), short(&text)));
                        }
                    }
                    if flag(cn, "selected")? {
                        if selected.is_some() {
                            return err(cn.line, "two <option selected> in one <select>");
                        }
                        selected = Some(options.len());
                    }
                    options.push(text);
                }
                // A browser shows the first option when none is marked.
                let selected = selected.or(if options.is_empty() { None } else { Some(0) });
                (FieldKind::Dropdown { options, selected }, st.width.unwrap_or(FIELD_W), st.height.unwrap_or(FIELD_H))
            }
            _ => {
                let ty = n.attr("type").map(str::to_ascii_lowercase);
                match ty.as_deref().unwrap_or("text") {
                    "text" => {
                        bad_attr("checked", "applies to check boxes and radio buttons only")?;
                        let value = n.attr("value").unwrap_or("").to_string();
                        (FieldKind::Text { value, multiline: false }, st.width.unwrap_or(FIELD_W), st.height.unwrap_or(FIELD_H))
                    }
                    t @ ("checkbox" | "radio") => {
                        let side = match (st.width, st.height) {
                            (None, None) => BOX,
                            (Some(a), None) | (None, Some(a)) => a,
                            (Some(a), Some(b)) if (a - b).abs() <= 0.001 => a,
                            (Some(a), Some(b)) => {
                                return err(line, format!("a {t} is a square; width {a} pt and height {b} pt differ"));
                            }
                        };
                        let checked = flag(n, "checked")?;
                        let kind = if t == "checkbox" {
                            bad_attr("value", "is not supported on a check box: a PDF form is never submitted, so the value has no use")?;
                            FieldKind::Checkbox { checked }
                        } else {
                            let Some(export) = n.attr("value").filter(|v| !v.is_empty()) else {
                                return err(line, "<input type=\"radio\"> needs a value: it names the button in its group");
                            };
                            // The group is the name; an id would make every button a group of its own.
                            let Some(group) = n.attr("name").filter(|v| !v.is_empty()) else {
                                return err(line, "<input type=\"radio\"> needs a name: the buttons of one group share it");
                            };
                            FieldKind::Radio { group: group.to_string(), export: export.to_string(), selected: checked }
                        };
                        (kind, side, side)
                    }
                    other => {
                        return err(
                            line,
                            format!("<input type=\"{}\"> is not supported (text, checkbox and radio are; a button or file input cannot work in a PDF)", short(other)),
                        );
                    }
                }
            }
        };
        self.anchors();
        self.doc.add_field(Field { name, kind, width, height, tooltip, required, read_only });
        Ok(())
    }
}

/// A table cell read from the page.
struct Cell {
    text: String,
    width: Option<f32>,
    th: bool,
    line: u32,
}

/// An inline element that covers only part of its paragraph, or a link that covers several blocks.
fn partial(n: &Node) -> String {
    let name = n.name.as_str();
    if name == "a" && n.attr("href").is_some() {
        return "a link must wrap the whole text of its paragraph: pdfgen links a whole block, so split the paragraph so that the link wraps all of one (for example <p><a href=...>text</a></p>)".to_string();
    }
    format!("<{name}> formats only part of its paragraph, and pdfgen draws a paragraph in one font: split the paragraph so that <{name}> wraps all of one (for example <p><{name}>text</{name}></p>)")
}

/// Records that the link wrapper covers segment `seg`; a link covers one block.
fn touch(w: &mut Wrapper<'_>, seg: usize, tree: &Tree) -> R<()> {
    if w.seg != usize::MAX && w.seg != seg {
        return err(
            tree.nodes[w.node].line,
            "a link covers one block (a paragraph, an image or an svg); split the paragraph or the link so that each <a> wraps one block",
        );
    }
    w.seg = seg;
    Ok(())
}
