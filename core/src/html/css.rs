//! The CSS subset of the HTML/CSS adapter (design note `docs/design/html-css.md`, section 3).
//!
//! Sources are the text of `<style>` elements ([`Sheet::add`]) and `style` attributes
//! ([`parse_inline`]). Everything outside the subset is an error naming the property,
//! value, unit or selector and its line; nothing is ignored, so `float: left` fails instead
//! of laying nothing out.
//!
//! # Accepted
//!
//! * Selectors: one type (`p`), class (`.note`) or id (`#top`) selector per rule, in comma
//!   lists. Combinators (descendant, `>`, `+`, `~`), compound selectors (`p.note`),
//!   pseudo-classes and pseudo-elements, attribute selectors, `*`, `@` rules (`@import`,
//!   `@media`, `@page`, ...) and `!important` are rejected by name. Type selectors and
//!   property names are case-insensitive; class and id names are case-sensitive.
//! * Properties (anything else is rejected by name; `margin` and `margin-*` with a note
//!   that the paragraph gap is fixed):
//!
//!   | property | values | field of [`Style`] |
//!   |---|---|---|
//!   | `font-size` | length, 1 to 618 pt | `font_size` (pt), inherited |
//!   | `font-weight` | `normal`, `bold`, 100 to 900 (600 and up is bold) | `bold`, inherited |
//!   | `font-family` | comma list of names, quoted or not | `font_family`, inherited |
//!   | `font-style` | `normal`, `italic`, `oblique` | `italic`, inherited |
//!   | `text-align` | `left`, `center`, `right`, `justify`, `start`, `end` | `text_align`, inherited |
//!   | `color` | a name, `#rgb`, `#rrggbb`, `rgb(r, g, b)` | `color` (`0xRRGGBB`), inherited |
//!   | `text-decoration`, `text-decoration-line` | `none`, `underline`, `line-through`, or the last two together | `decoration` (bits), added to the parent's |
//!   | `letter-spacing` | `normal`, or a length (may be negative) in `px`, `pt`, `pc`, `mm`, `cm`, `in` or `em` | `letter_spacing` (pt), inherited |
//!   | `line-height` | `normal`, a number, or a length in the units above or `%` | `line_height`, inherited |
//!   | `width`, `height` | length, above 0 and at most 14400 pt | `width`, `height` |
//!   | `page-break-before`, `break-before` | `always`/`page` (break), `auto`/`avoid` (none) | `break_before` |
//!   | `page-break-after`, `break-after` | same | `break_after` |
//!   | `display` | `none`, `block`, `inline` | `display` |
//!
//! * Lengths: a number with `px` (1 px = 0.75 pt), `pt`, `pc` (12 pt), `mm`, `cm` or `in`;
//!   a bare `0` is 0 pt. `%`, `em`, `rem`, `vw` and every other unit are rejected by name (but
//!   `letter-spacing` takes `em` and `line-height` takes `em` and `%`, both of the element's own
//!   font size), as are a missing unit, a negative number, `auto` and the keywords `inherit`,
//!   `initial`, `unset`, `revert`. The values of `letter-spacing` and `line-height` are clamped
//!   by the converter to what the core accepts (-2 to 50 pt; 0.8 to 3 times the font size).
//! * The `page-break-*` and `break-*` spellings are aliases: they set the same field and the
//!   later declaration wins. Values other than the four listed (`left`, `column`, ...) are
//!   rejected.
//!
//! # Resolution
//!
//! Rules apply by specificity (id, then class, then type), then source order (across all
//! [`Sheet::add`] calls, in call order); the `style` attribute beats every rule; there is no
//! `!important`. `font-size`, `font-weight`, `font-family`, `font-style`, `text-align`, `color`,
//! `letter-spacing` and `line-height` inherit from the parent's computed [`Style`]; the
//! other properties do not. `text-decoration` is added to the parent's, as a decoration is
//! drawn across its descendants and cannot be switched off inside them.
//!
//! The converter gets browser-like defaults by adding [`UA_CSS`] first:
//!
//! ```text
//! let mut sheet = css::Sheet::default();
//! sheet.add(css::UA_CSS, 1)?;                         // h1..h6 sizes and bold, pre
//! sheet.add(&style_text, style_text_node.line)?;      // each <style>, in document order
//! // per element, parents first (the root's parent is Style::default()):
//! let inline = match node.attr("style") {
//!     Some(t) => Some(css::parse_inline(t, node.line)?),
//!     None => None,
//! };
//! let classes: Vec<&str> = node.classes().collect();
//! let style = sheet.computed(&node.name, &classes, node.attr("id"), inline.as_ref(), &parent);
//! ```
//!
//! Because the UA rules are type selectors added first, any author rule on the same element
//! wins over them (equal specificity, later order), and they win over inheritance.
//!
//! Work per element is proportional to the rules whose key (type, class, id) it carries;
//! a style sheet set is limited to [`MAX_SELECTORS`] selectors to keep that bounded.
//!
//! Errors are `line N: ...` where `N` is `first_line` plus the line within the CSS text.
//! The parsers are iterative, linear, and never panic on any input.

use crate::snippet::short;
use crate::Align;
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

/// Most selectors (counting each member of a comma list) across all added style sheets.
pub(crate) const MAX_SELECTORS: usize = 1000;

/// Most declarations in one block or `style` attribute (empty ones do not count).
pub(crate) const MAX_DECLARATIONS: usize = 256;

/// Most names in one `font-family` list.
pub(crate) const MAX_FAMILIES: usize = 32;

/// The default style sheet of the adapter: heading sizes and weight, and `pre` in the
/// built-in monospace face. Add it before any author sheet.
pub(crate) const UA_CSS: &str = "h1 { font-size: 24pt; font-weight: bold }\n\
h2 { font-size: 20pt; font-weight: bold }\n\
h3 { font-size: 16pt; font-weight: bold }\n\
h4 { font-size: 14pt; font-weight: bold }\n\
h5 { font-size: 12pt; font-weight: bold }\n\
h6 { font-size: 11pt; font-weight: bold }\n\
pre { font-family: monospace }\n";

/// A value of `display`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Display {
    /// `display: none`: the element and its subtree are skipped.
    Hidden,
    Block,
    Inline,
}

/// `text-decoration` bit: `underline`.
pub(crate) const UNDERLINE: u8 = 1;
/// `text-decoration` bit: `line-through`.
pub(crate) const STRIKE: u8 = 2;

/// A `letter-spacing` value; `computed` turns `Em` into points of the element's own font size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Spacing {
    Pt(f32),
    Em(f32),
}

/// A `line-height` value: `Factor` is a bare number, `Em` (also `%`) and `Pt` are lengths. `computed` turns `Em`
/// into points of the element's own font size, which descendants inherit as a length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineHeight {
    Normal,
    Factor(f32),
    Pt(f32),
    Em(f32),
}

/// A set of property values; `None` means "not specified". As the result of
/// [`Sheet::computed`] the inherited fields include the parent's values.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Style {
    /// `font-size` in points (inherited).
    pub font_size: Option<f32>,
    /// `font-weight`: `true` for bold (inherited).
    pub bold: Option<bool>,
    /// `font-family`: the names in order, quotes removed, as written (inherited).
    pub font_family: Option<Rc<[String]>>,
    /// `font-style`: `true` for `italic` and `oblique` (inherited).
    pub italic: Option<bool>,
    /// `text-align` (inherited); `start` and `end` are `Left` and `Right`.
    pub text_align: Option<Align>,
    /// `color` as `0xRRGGBB` (inherited).
    pub color: Option<u32>,
    /// `text-decoration`: [`UNDERLINE`] and [`STRIKE`] bits; in a computed style the parent's bits are included.
    pub decoration: Option<u8>,
    /// `letter-spacing` (inherited). A computed style holds it in points.
    pub letter_spacing: Option<Spacing>,
    /// `line-height` (inherited). A computed style holds no `Em`.
    pub line_height: Option<LineHeight>,
    /// `width` in points.
    pub width: Option<f32>,
    /// `height` in points.
    pub height: Option<f32>,
    /// `page-break-before` / `break-before`: `true` to break.
    pub break_before: Option<bool>,
    /// `page-break-after` / `break-after`: `true` to break.
    pub break_after: Option<bool>,
    pub display: Option<Display>,
}

impl Style {
    /// Sets every field `o` specifies.
    fn overlay(&mut self, o: &Style) {
        self.font_size = o.font_size.or(self.font_size);
        self.bold = o.bold.or(self.bold);
        self.font_family = o.font_family.clone().or_else(|| self.font_family.take());
        self.italic = o.italic.or(self.italic);
        self.text_align = o.text_align.or(self.text_align);
        self.color = o.color.or(self.color);
        self.decoration = o.decoration.or(self.decoration);
        self.letter_spacing = o.letter_spacing.or(self.letter_spacing);
        self.line_height = o.line_height.or(self.line_height);
        self.width = o.width.or(self.width);
        self.height = o.height.or(self.height);
        self.break_before = o.break_before.or(self.break_before);
        self.break_after = o.break_after.or(self.break_after);
        self.display = o.display.or(self.display);
    }
}

/// Parses the value of a `style` attribute that starts on line `first_line`.
pub(crate) fn parse_inline(text: &str, first_line: u32) -> Result<Style, String> {
    let line0 = first_line as usize;
    let text = blank_comments(text, line0)?;
    let c = Ctx { s: &text, b: text.as_bytes(), line0 };
    Ok(c.declarations(0, None)?.0)
}

/// Rules of the added `<style>` texts, indexed by what an element must carry to match.
#[derive(Default)]
pub(crate) struct Sheet {
    blocks: Vec<Style>,
    /// Per key: (priority, block index). Priority is specificity then order.
    by_type: HashMap<String, Vec<(u64, usize)>>,
    by_class: HashMap<String, Vec<(u64, usize)>>,
    by_id: HashMap<String, Vec<(u64, usize)>>,
    selectors: usize,
    order: u32,
}

impl Sheet {
    /// Parses the text of a `<style>` whose first byte is on line `first_line` and appends
    /// its rules after those already added. On error the sheet is unchanged. Its selectors
    /// count against [`MAX_SELECTORS`].
    pub(crate) fn add(&mut self, css: &str, first_line: u32) -> Result<(), String> {
        let line0 = first_line as usize;
        let text = blank_comments(css, line0)?;
        // The limit is enforced while parsing, so an oversized sheet stops at its first excess selector.
        let rules = Ctx { s: &text, b: text.as_bytes(), line0 }.rules(MAX_SELECTORS - self.selectors)?;
        self.selectors += rules.iter().map(|r| r.0.len()).sum::<usize>();
        for (sels, style) in rules {
            let block = self.blocks.len();
            self.blocks.push(style);
            for sel in sels {
                self.order += 1;
                let (map, key, spec) = match sel {
                    Selector::Type(n) => (&mut self.by_type, n, 1u64),
                    Selector::Class(n) => (&mut self.by_class, n, 1 << 8),
                    Selector::Id(n) => (&mut self.by_id, n, 1 << 16),
                };
                let prio = (spec << 32) | u64::from(self.order);
                map.entry(key).or_default().push((prio, block));
            }
        }
        Ok(())
    }

    /// The style of an element: the inherited properties of `parent`, then the matching
    /// rules by specificity and order, then the `style` attribute (`inline`). `name` is the
    /// lowercase element name; `classes` and `id` come from its attributes. For the root
    /// pass `&Style::default()` as `parent`.
    pub(crate) fn computed(
        &self,
        name: &str,
        classes: &[&str],
        id: Option<&str>,
        inline: Option<&Style>,
        parent: &Style,
    ) -> Style {
        self.computed_with(name, classes, id, inline, parent, None)
    }

    /// [`Sheet::computed`] with `hint`, the values of presentational attributes (`align`): they count as the
    /// weakest rule, below every rule of the sheet.
    pub(crate) fn computed_with(
        &self,
        name: &str,
        classes: &[&str],
        id: Option<&str>,
        inline: Option<&Style>,
        parent: &Style,
        hint: Option<&Style>,
    ) -> Style {
        let mut hits: Vec<(u64, usize)> = Vec::new();
        // Each list is already in priority order, so one list needs no sort and several are runs for the
        // (run-adaptive) stable sort. A repeated class name must not add its rules twice.
        let mut lists = 0usize;
        if let Some(v) = self.by_type.get(name) {
            hits.extend_from_slice(v);
            lists += 1;
        }
        for (i, c) in classes.iter().enumerate() {
            if classes[..i].contains(c) {
                continue;
            }
            if let Some(v) = self.by_class.get(*c) {
                hits.extend_from_slice(v);
                lists += 1;
            }
        }
        if let Some(v) = id.and_then(|i| self.by_id.get(i)) {
            hits.extend_from_slice(v);
            lists += 1;
        }
        if lists > 1 {
            hits.sort();
        }
        let mut s = Style {
            font_size: parent.font_size,
            bold: parent.bold,
            font_family: parent.font_family.clone(),
            italic: parent.italic,
            text_align: parent.text_align,
            color: parent.color,
            letter_spacing: parent.letter_spacing,
            line_height: parent.line_height,
            ..Style::default()
        };
        if let Some(h) = hint {
            s.overlay(h);
        }
        for &(_, b) in &hits {
            s.overlay(&self.blocks[b]);
        }
        if let Some(i) = inline {
            s.overlay(i);
        }
        // The parent's decorations stay, whatever this element says.
        if parent.decoration.is_some() || s.decoration.is_some() {
            s.decoration = Some(parent.decoration.unwrap_or(0) | s.decoration.unwrap_or(0));
        }
        // An `em` is this element's font size; descendants inherit the length, not the factor.
        let size = s.font_size.unwrap_or(super::convert::DEFAULT_SIZE);
        if let Some(Spacing::Em(e)) = s.letter_spacing {
            s.letter_spacing = Some(Spacing::Pt(e * size));
        }
        if let Some(LineHeight::Em(e)) = s.line_height {
            s.line_height = Some(LineHeight::Pt(e * size));
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Selector {
    Type(String),
    Class(String),
    Id(String),
}

type Rule = (Vec<Selector>, Style);

fn is_css_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80
}

fn trim_css(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii() && is_css_ws(c as u8))
}

fn newlines(b: &[u8]) -> usize {
    b.iter().filter(|&&c| c == b'\n').count()
}

/// Replaces every comment by spaces (newlines kept), so offsets and lines are unchanged.
/// Comment markers inside strings are not comments.
fn blank_comments(s: &str, line0: usize) -> Result<Cow<'_, str>, String> {
    if !s.contains("/*") {
        return Ok(Cow::Borrowed(s));
    }
    let b = s.as_bytes();
    let mut out = b.to_vec();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q && b[i] != b'\n' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let Some(rel) = s[i + 2..].find("*/") else {
                    return Err(format!(
                        "line {}: unterminated comment",
                        line0 + newlines(&b[..i])
                    ));
                };
                let end = i + 2 + rel + 2;
                for o in &mut out[i..end] {
                    if *o != b'\n' {
                        *o = b' ';
                    }
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    Ok(Cow::Owned(String::from_utf8_lossy(&out).into_owned()))
}

/// A comment-free text and the line its first byte is on.
struct Ctx<'a> {
    s: &'a str,
    b: &'a [u8],
    line0: usize,
}

impl Ctx<'_> {
    fn err(&self, pos: usize, msg: impl AsRef<str>) -> String {
        let p = pos.min(self.b.len());
        format!("line {}: {}", self.line0 + newlines(&self.b[..p]), msg.as_ref())
    }

    fn skip_ws(&self, mut p: usize) -> usize {
        while self.b.get(p).is_some_and(|&c| is_css_ws(c)) {
            p += 1;
        }
        p
    }

    fn ident_end(&self, mut p: usize) -> usize {
        while self.b.get(p).is_some_and(|&c| is_ident_byte(c)) {
            p += 1;
        }
        p
    }

    /// Offset past the string that starts with the quote at `p`.
    fn string_end(&self, p: usize) -> Result<usize, String> {
        let quote = self.b[p];
        let mut q = p + 1;
        loop {
            match self.b.get(q) {
                None | Some(b'\n') => return Err(self.err(p, "unterminated string")),
                Some(b'\\') => q += 2,
                Some(&c) if c == quote => return Ok(q + 1),
                Some(_) => q += 1,
            }
        }
    }

    /// Offset of the first of `stops` at or after `p`, outside strings; the length if none.
    fn scan_to(&self, mut p: usize, stops: &[u8]) -> Result<usize, String> {
        while p < self.b.len() {
            let c = self.b[p];
            if stops.contains(&c) {
                return Ok(p);
            }
            p = if c == b'"' || c == b'\'' { self.string_end(p)? } else { p + 1 };
        }
        Ok(self.b.len())
    }

    fn rules(&self, mut room: usize) -> Result<Vec<Rule>, String> {
        let mut rules = Vec::new();
        let mut p = 0;
        loop {
            p = self.skip_ws(p);
            if p >= self.b.len() {
                return Ok(rules);
            }
            if self.b[p] == b'@' {
                let name = self.s[p + 1..self.ident_end(p + 1)].to_ascii_lowercase();
                return Err(if name.is_empty() {
                    self.err(p, "stray `@`")
                } else {
                    self.err(p, format!("at-rule `@{name}` is not supported"))
                });
            }
            let end = self.scan_to(p, b"{};")?;
            match self.b.get(end) {
                Some(b'{') => {}
                Some(&c) => return Err(self.err(end, format!("unexpected `{}`", c as char))),
                None => {
                    return Err(self.err(
                        p,
                        format!(
                            "selector `{}` is not followed by a `{{ }}` block",
                            short(trim_css(&self.s[p..]))
                        ),
                    ));
                }
            }
            let sels = self.selectors(p, end, &mut room)?;
            let (style, next) = self.declarations(end + 1, Some(end))?;
            rules.push((sels, style));
            p = next;
        }
    }

    fn selectors(&self, mut start: usize, end: usize, room: &mut usize) -> Result<Vec<Selector>, String> {
        let mut sels = Vec::new();
        loop {
            if *room == 0 {
                let at = self.skip_ws(start).min(end);
                return Err(self.err(at, format!("more than {MAX_SELECTORS} selectors in the style sheets")));
            }
            *room -= 1;
            let e = self.s[start..end].find(',').map_or(end, |i| start + i);
            sels.push(self.selector(start, e)?);
            if e == end {
                return Ok(sels);
            }
            start = e + 1;
        }
    }

    fn selector(&self, start: usize, end: usize) -> Result<Selector, String> {
        let part = &self.s[start..end];
        let t = trim_css(part);
        let pos = start + (part.len() - part.trim_start_matches(|c: char| c.is_ascii() && is_css_ws(c as u8)).len());
        if t.is_empty() {
            return Err(self.err(pos, "empty selector in a comma list"));
        }
        let no = |why: &str| self.err(pos, format!("selector `{}` is not supported: {why}", short(t)));
        let tb = t.as_bytes();
        let (sigil, from) = match tb[0] {
            b'.' | b'#' => (tb[0], 1),
            c if c.is_ascii_alphabetic() => (b't', 0),
            b'*' => return Err(no("the universal selector `*` is not allowed")),
            b'[' => return Err(no("attribute selectors are not allowed")),
            b':' => return Err(no("pseudo-classes and pseudo-elements are not allowed")),
            b'>' | b'+' | b'~' => return Err(no("combinators are not allowed")),
            _ => return Err(self.err(pos, format!("invalid selector `{}`", short(t)))),
        };
        let e = self.ident_end(pos + from) - pos;
        if e == from || tb[from].is_ascii_digit() {
            return Err(self.err(pos, format!("invalid selector `{}`", short(t))));
        }
        if let Some(&c) = tb.get(e) {
            return Err(match c {
                c if is_css_ws(c) || matches!(c, b'>' | b'+' | b'~') => {
                    no("combinators (descendant, `>`, `+`, `~`) are not allowed")
                }
                b'.' | b'#' => no("compound selectors are not allowed; use one type, class or id"),
                b'[' => no("attribute selectors are not allowed"),
                b':' => no("pseudo-classes and pseudo-elements are not allowed"),
                _ => self.err(pos, format!("invalid selector `{}`", short(t))),
            });
        }
        let name = &t[from..e];
        Ok(match sigil {
            b'.' => Selector::Class(name.to_string()),
            b'#' => Selector::Id(name.to_string()),
            _ => Selector::Type(name.to_ascii_lowercase()),
        })
    }

    /// Declarations from `p`. In a block (`open` is the offset of its `{`) they end at the
    /// matching `}` and the result carries the offset past it; otherwise at the end of the text.
    fn declarations(&self, mut p: usize, open: Option<usize>) -> Result<(Style, usize), String> {
        let mut st = Style::default();
        let mut count = 0usize;
        loop {
            p = self.skip_ws(p);
            match (self.b.get(p), open) {
                (None, Some(o)) => return Err(self.err(o, "the block is not closed (missing `}`)")),
                (None, None) => return Ok((st, p)),
                (Some(b'}'), Some(_)) => return Ok((st, p + 1)),
                (Some(b'}'), None) => return Err(self.err(p, "unexpected `}`")),
                (Some(b';'), _) => {
                    p += 1;
                    continue;
                }
                _ => {}
            }
            let end = self.scan_to(p, b";}{")?;
            if self.b.get(end) == Some(&b'{') {
                return Err(self.err(end, "nested blocks and nested rules are not supported"));
            }
            count += 1;
            if count > MAX_DECLARATIONS {
                return Err(self.err(p, format!("more than {MAX_DECLARATIONS} declarations in one block")));
            }
            self.declaration(p, end, &mut st)?;
            p = end;
        }
    }

    fn declaration(&self, start: usize, end: usize, st: &mut Style) -> Result<(), String> {
        let seg = &self.s[start..end];
        let Some(colon) = seg.find(':') else {
            return Err(self.err(start, format!("declaration `{}` has no `:`", short(trim_css(seg)))));
        };
        let name = trim_css(&seg[..colon]);
        let value = trim_css(&seg[colon + 1..]);
        if name.is_empty() || !name.bytes().all(is_ident_byte) {
            return Err(self.err(start, format!("invalid property name `{}`", short(name))));
        }
        let name = name.to_ascii_lowercase();
        let known = matches!(
            name.as_str(),
            "font-size"
                | "font-weight"
                | "font-family"
                | "width"
                | "height"
                | "page-break-before"
                | "page-break-after"
                | "break-before"
                | "break-after"
                | "display"
                | "font-style"
                | "text-align"
                | "color"
                | "text-decoration"
                | "text-decoration-line"
                | "letter-spacing"
                | "line-height"
        );
        if !known {
            return Err(self.err(
                start,
                if name == "margin" || name.starts_with("margin-") {
                    format!("property `{name}` is not supported (the paragraph gap is fixed; margins cannot be set)")
                } else {
                    format!(
                        "property `{}` is not supported (supported: font-size, font-weight, font-family, font-style, text-align, color, text-decoration, letter-spacing, line-height, width, height, page-break-before, page-break-after, break-before, break-after, display)",
                        short(&name)
                    )
                },
            ));
        }
        if value.is_empty() {
            return Err(self.err(start, format!("property `{name}` has no value")));
        }
        if let Some(i) = self.bang(value) {
            let rest = trim_css(&value[i + 1..]);
            return Err(self.err(
                start,
                if rest.eq_ignore_ascii_case("important") {
                    format!("`!important` is not supported (property `{name}`)")
                } else {
                    format!("unexpected `!` in the value of `{name}`")
                },
            ));
        }
        for kw in ["inherit", "initial", "unset", "revert"] {
            if value.eq_ignore_ascii_case(kw) {
                return Err(self.err(start, format!("value `{kw}` of `{name}` is not supported")));
            }
        }
        match name.as_str() {
            "font-size" => {
                let pt = self.length(start, &name, value)?;
                if !(1.0..=618.0).contains(&pt) {
                    return Err(self.err(
                        start,
                        format!("font-size `{value}` is outside the supported 1 to 618 pt"),
                    ));
                }
                st.font_size = Some(pt as f32);
            }
            "width" | "height" => {
                let pt = self.length(start, &name, value)?;
                if !(pt > 0.0 && pt <= 14400.0) {
                    return Err(self.err(
                        start,
                        format!("{name} `{value}` must be above 0 and at most 14400 pt"),
                    ));
                }
                if name == "width" {
                    st.width = Some(pt as f32);
                } else {
                    st.height = Some(pt as f32);
                }
            }
            "font-weight" => st.bold = Some(self.weight(start, value)?),
            "font-family" => st.font_family = Some(self.families(start, value)?),
            "font-style" => {
                st.italic = Some(match value.to_ascii_lowercase().as_str() {
                    "normal" => false,
                    "italic" | "oblique" => true,
                    _ => return Err(self.err(start, format!("font-style `{}` is not supported (use normal, italic or oblique)", short(value)))),
                });
            }
            "text-align" => {
                st.text_align = Some(match value.to_ascii_lowercase().as_str() {
                    "left" | "start" => Align::Left,
                    "center" => Align::Center,
                    "right" | "end" => Align::Right,
                    "justify" => Align::Justify,
                    _ => {
                        return Err(self.err(start, format!("text-align `{}` is not supported (use left, center, right, justify, start or end)", short(value))));
                    }
                });
            }
            "color" => {
                // A valid colour is short; refusing a long value first keeps a hostile `rgb(` list from being split.
                if value.len() > 64 {
                    return Err(self.err(start, format!("color `{}` is too long to be a colour", short(value))));
                }
                st.color = Some(crate::svg::parse_css_color(value).map_err(|_| {
                    self.err(start, format!("color `{}` is not supported (use a colour name, #rgb, #rrggbb or rgb(r, g, b))", short(value)))
                })?);
            }
            "text-decoration" | "text-decoration-line" => st.decoration = Some(self.decoration(start, &name, value)?),
            "letter-spacing" => {
                st.letter_spacing = Some(if value.eq_ignore_ascii_case("normal") {
                    Spacing::Pt(0.0)
                } else {
                    match self.quantity(start, &name, value)? {
                        (n, unit) if unit.eq_ignore_ascii_case("em") => Spacing::Em(n as f32),
                        (n, unit) => Spacing::Pt(self.points(start, &name, value, n, unit)? as f32),
                    }
                });
            }
            "line-height" => {
                st.line_height = Some(if value.eq_ignore_ascii_case("normal") {
                    LineHeight::Normal
                } else {
                    match self.quantity(start, &name, value)? {
                        (n, _) if n < 0.0 => return Err(self.err(start, format!("line-height `{}` is negative", short(value)))),
                        (n, "") => LineHeight::Factor(n as f32),
                        (n, "%") => LineHeight::Em(n as f32 / 100.0),
                        (n, unit) if unit.eq_ignore_ascii_case("em") => LineHeight::Em(n as f32),
                        (n, unit) => LineHeight::Pt(self.points(start, &name, value, n, unit)? as f32),
                    }
                });
            }
            "page-break-before" | "break-before" => st.break_before = Some(self.page_break(start, &name, value)?),
            "page-break-after" | "break-after" => st.break_after = Some(self.page_break(start, &name, value)?),
            _ => {
                st.display = Some(match value.to_ascii_lowercase().as_str() {
                    "none" => Display::Hidden,
                    "block" => Display::Block,
                    "inline" => Display::Inline,
                    _ => {
                        return Err(self.err(
                            start,
                            format!("display `{}` is not supported (use none, block or inline)", short(value)),
                        ));
                    }
                });
            }
        }
        Ok(())
    }

    /// Offset of the first `!` in `v` outside strings.
    fn bang(&self, v: &str) -> Option<usize> {
        let b = v.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'!' => return Some(i),
                q @ (b'"' | b'\'') => {
                    i += 1;
                    while i < b.len() && b[i] != q {
                        if b[i] == b'\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        None
    }

    /// `text-decoration`: `none`, or `underline` and `line-through` in either order.
    fn decoration(&self, pos: usize, prop: &str, v: &str) -> Result<u8, String> {
        let bad = |what: &str| Err(self.err(pos, format!("{prop} `{}` is not supported ({what})", short(v))));
        let (mut bits, mut none) = (0u8, false);
        for (n, word) in v.split(|c: char| c.is_ascii() && is_css_ws(c as u8)).filter(|w| !w.is_empty()).enumerate() {
            if n >= 4 {
                return bad("use none, underline, line-through, or the last two together");
            }
            match word.to_ascii_lowercase().as_str() {
                "none" => none = true,
                "underline" => bits |= UNDERLINE,
                "line-through" => bits |= STRIKE,
                "overline" | "blink" => return bad("pdfgen draws underline and line-through only"),
                _ => return bad("use none, underline, line-through, or the last two together; a style, colour or thickness is not supported"),
            }
        }
        if none && bits != 0 {
            return bad("none cannot be combined with another value");
        }
        Ok(bits)
    }

    /// A signed number with a lower-case unit suffix (possibly empty) as one token. The magnitude is clamped to
    /// 10^9, so no later arithmetic overflows however many digits it had.
    fn quantity<'v>(&self, pos: usize, prop: &str, v: &'v str) -> Result<(f64, &'v str), String> {
        let b = v.as_bytes();
        if b.iter().any(|&c| is_css_ws(c)) {
            return Err(self.err(pos, format!("{prop} `{}` must be a single value", short(v))));
        }
        let mut i = usize::from(matches!(b[0], b'+' | b'-'));
        let digits_from = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        let mut digits = i - digits_from;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let frac = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            digits += i - frac;
        }
        if digits == 0 {
            return Err(self.err(pos, format!("{prop} `{}` is not a number or length (use normal, a number, or a length with a unit)", short(v))));
        }
        let n = v[..i].parse::<f64>().map_or(0.0, |n| n.clamp(-1e9, 1e9));
        Ok((n, &v[i..]))
    }

    /// `n` of an absolute `unit` in points; a bare 0 needs no unit.
    fn points(&self, pos: usize, prop: &str, v: &str, n: f64, unit: &str) -> Result<f64, String> {
        let factor = match unit.to_ascii_lowercase().as_str() {
            "" if n == 0.0 => 0.0,
            "" => return Err(self.err(pos, format!("{prop} `{}` needs a unit (use px, pt, pc, mm, cm or in)", short(v)))),
            "px" => 0.75,
            "pt" => 1.0,
            "pc" => 12.0,
            "mm" => 72.0 / 25.4,
            "cm" => 72.0 / 2.54,
            "in" => 72.0,
            _ => return Err(self.err(pos, format!("unit `{}` of {prop} is not supported (use px, pt, pc, mm, cm or in)", short(unit)))),
        };
        Ok(n * factor)
    }

    /// A length of `prop` in points.
    fn length(&self, pos: usize, prop: &str, v: &str) -> Result<f64, String> {
        const USE: &str = "use px, pt, pc, mm, cm or in";
        let b = v.as_bytes();
        if b.iter().any(|&c| is_css_ws(c)) {
            return Err(self.err(pos, format!("{prop} `{}` must be a single length", short(v))));
        }
        let mut i = usize::from(matches!(b[0], b'+' | b'-'));
        let digits_from = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        let mut digits = i - digits_from;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let frac = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            digits += i - frac;
        }
        if digits == 0 {
            return Err(self.err(pos, format!("{prop} `{}` is not a length ({USE})", short(v))));
        }
        let Ok(n) = v[..i].parse::<f64>() else {
            return Err(self.err(pos, format!("{prop} `{}` is not a length ({USE})", short(v))));
        };
        if n < 0.0 {
            return Err(self.err(pos, format!("{prop} `{}` is negative", short(v))));
        }
        let unit = v[i..].to_ascii_lowercase();
        let factor = match unit.as_str() {
            "" if n == 0.0 => 0.0,
            "" => return Err(self.err(pos, format!("{prop} `{}` needs a unit ({USE})", short(v)))),
            "px" => 0.75,
            "pt" => 1.0,
            "pc" => 12.0,
            "mm" => 72.0 / 25.4,
            "cm" => 72.0 / 2.54,
            "in" => 72.0,
            _ => {
                return Err(self.err(
                    pos,
                    format!("unit `{}` of {prop} is not supported ({USE})", short(&v[i..])),
                ));
            }
        };
        let pt = n * factor;
        if !pt.is_finite() {
            return Err(self.err(pos, format!("{prop} `{}` is too large", short(v))));
        }
        Ok(pt)
    }

    fn weight(&self, pos: usize, v: &str) -> Result<bool, String> {
        match v.to_ascii_lowercase().as_str() {
            "normal" => Ok(false),
            "bold" => Ok(true),
            n if n.bytes().all(|c| c.is_ascii_digit()) => match n.parse::<u32>() {
                Ok(w @ 100..=900) => Ok(w >= 600),
                _ => Err(self.err(pos, format!("font-weight `{}` is out of range (100 to 900)", short(v)))),
            },
            _ => Err(self.err(
                pos,
                format!("font-weight `{}` is not supported (use normal, bold or 100 to 900)", short(v)),
            )),
        }
    }

    fn page_break(&self, pos: usize, prop: &str, v: &str) -> Result<bool, String> {
        match v.to_ascii_lowercase().as_str() {
            "always" | "page" => Ok(true),
            "auto" | "avoid" => Ok(false),
            _ => Err(self.err(
                pos,
                format!("{prop} `{}` is not supported (use always, page, auto or avoid)", short(v)),
            )),
        }
    }

    fn families(&self, pos: usize, v: &str) -> Result<Rc<[String]>, String> {
        let b = v.as_bytes();
        let mut names = Vec::new();
        let (mut start, mut i) = (0, 0);
        loop {
            // Quotes were validated by `scan_to`, so a string always has its closing quote.
            while i < b.len() && b[i] != b',' {
                if b[i] == b'"' || b[i] == b'\'' {
                    let q = b[i];
                    i += 1;
                    while i < b.len() && b[i] != q {
                        if b[i] == b'\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                }
                i += 1;
            }
            let i_end = i.min(b.len());
            if names.len() >= MAX_FAMILIES {
                return Err(self.err(pos, format!("font-family lists more than {MAX_FAMILIES} names; at most {MAX_FAMILIES} are supported")));
            }
            names.push(self.family(pos, trim_css(&v[start..i_end]))?);
            if i >= b.len() {
                return Ok(names.into());
            }
            i += 1;
            start = i;
        }
    }

    fn family(&self, pos: usize, item: &str) -> Result<String, String> {
        let bad = || {
            self.err(
                pos,
                format!("font-family name `{}` is not valid (quote names with special characters)", short(item)),
            )
        };
        let b = item.as_bytes();
        match b.first() {
            None => Err(self.err(pos, "font-family has an empty name")),
            Some(&q @ (b'"' | b'\'')) => {
                let inner = &item[1..];
                let Some(inner) = inner.strip_suffix(q as char) else {
                    return Err(bad());
                };
                if inner.is_empty() || inner.chars().any(|c| c == '"' || c == '\'' || c == '\\' || c.is_control()) {
                    return Err(bad());
                }
                Ok(inner.to_string())
            }
            Some(_) => {
                let mut name = String::new();
                for word in item.split(|c: char| c.is_ascii() && is_css_ws(c as u8)).filter(|w| !w.is_empty()) {
                    if !word.bytes().all(is_ident_byte) || word.as_bytes()[0].is_ascii_digit() {
                        return Err(bad());
                    }
                    if !name.is_empty() {
                        name.push(' ');
                    }
                    name.push_str(word);
                }
                Ok(name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sheet(css: &str) -> Sheet {
        let mut s = Sheet::default();
        s.add(css, 1).unwrap_or_else(|e| panic!("{e}\n{css}"));
        s
    }

    fn inline(css: &str) -> Style {
        parse_inline(css, 1).unwrap_or_else(|e| panic!("{e}\n{css}"))
    }

    fn root(s: &Sheet, name: &str, classes: &str, id: Option<&str>) -> Style {
        let cl: Vec<&str> = classes.split_whitespace().collect();
        s.computed(name, &cl, id, None, &Style::default())
    }

    fn size(s: &Sheet, name: &str, classes: &str, id: Option<&str>) -> Option<f32> {
        root(s, name, classes, id).font_size
    }

    /// An error must contain every fragment, and start with the line.
    fn bad_inline(css: &str, line: u32, want: &[&str]) {
        match parse_inline(css, 1) {
            Ok(_) => panic!("accepted: {css}"),
            Err(e) => check(&e, line, want, css),
        }
    }

    fn bad_sheet(css: &str, line: u32, want: &[&str]) {
        match Sheet::default().add(css, 1) {
            Ok(()) => panic!("accepted: {css}"),
            Err(e) => check(&e, line, want, css),
        }
    }

    fn check(e: &str, line: u32, want: &[&str], css: &str) {
        assert!(e.starts_with(&format!("line {line}: ")), "error `{e}` is not on line {line} for {css}");
        for w in want {
            assert!(e.contains(w), "error `{e}` lacks `{w}` for {css}");
        }
    }

    #[test]
    fn specificity_beats_order() {
        let s = sheet(".a { font-size: 20pt } p { font-size: 10pt } #x { font-size: 30pt } .b { font-size: 25pt }");
        assert_eq!(size(&s, "p", "", None), Some(10.0));
        assert_eq!(size(&s, "p", "a", None), Some(20.0));
        assert_eq!(size(&s, "p", "a", Some("x")), Some(30.0));
        assert_eq!(size(&s, "p", "", Some("x")), Some(30.0));
        assert_eq!(size(&s, "div", "", None), None);
        // a class beats a later type rule, whatever the order in the class attribute
        assert_eq!(size(&s, "p", "b a", None), Some(25.0));
        assert_eq!(size(&s, "p", "a b", None), Some(25.0));
    }

    #[test]
    fn order_decides_equal_specificity() {
        let s = sheet("p { font-size: 10pt } p { font-size: 11pt }");
        assert_eq!(size(&s, "p", "", None), Some(11.0));
        // later sheets come after earlier ones
        let mut s = sheet("p { font-size: 10pt }");
        s.add("p { font-size: 12pt }", 1).expect("add");
        assert_eq!(size(&s, "p", "", None), Some(12.0));
        // a property missing from the winner is taken from the loser
        let s = sheet("p { font-size: 10pt; font-weight: bold } p { font-size: 11pt }");
        let r = root(&s, "p", "", None);
        assert_eq!((r.font_size, r.bold), (Some(11.0), Some(true)));
        // a later `auto` break resets an earlier `always` of the same property family
        let s = sheet("p { page-break-before: always } p { break-before: auto }");
        assert_eq!(root(&s, "p", "", None).break_before, Some(false));
    }

    #[test]
    fn comma_lists_have_per_selector_specificity() {
        let s = sheet("h1, .a, #z { font-weight: bold } h1 { font-size: 20pt } h1, .a { font-size: 10pt }");
        assert!(root(&s, "h1", "", None).bold == Some(true));
        assert!(root(&s, "p", "a", None).bold == Some(true));
        assert!(root(&s, "p", "", Some("z")).bold == Some(true));
        assert_eq!(root(&s, "p", "", None).bold, None);
        // `h1` (last list) beats the earlier `h1`; `.a` beats the type selector
        assert_eq!(size(&s, "h1", "", None), Some(10.0));
        assert_eq!(size(&s, "h1", "a", None), Some(10.0));
        let s = sheet(".a, p { font-size: 10pt } p { font-size: 20pt }");
        assert_eq!(size(&s, "p", "a", None), Some(10.0));
        assert_eq!(size(&s, "p", "", None), Some(20.0));
    }

    #[test]
    fn inline_beats_rules() {
        let s = sheet("#x { font-size: 30pt; font-weight: bold } .a { font-size: 20pt }");
        let i = inline("font-size: 8pt");
        let cl = ["a"];
        let r = s.computed("p", &cl, Some("x"), Some(&i), &Style::default());
        assert_eq!((r.font_size, r.bold), (Some(8.0), Some(true)));
        // an inline `normal` beats a rule's `bold`
        let i = inline("font-weight: normal");
        assert_eq!(s.computed("p", &cl, Some("x"), Some(&i), &Style::default()).bold, Some(false));
    }

    #[test]
    fn inheritance() {
        let s = sheet("div { font-size: 12pt; font-weight: bold; font-family: Courier; width: 100pt; height: 50pt; page-break-before: always; page-break-after: page; display: block } .c { font-size: 9pt }");
        let div = root(&s, "div", "", None);
        assert_eq!(div.font_family.as_deref(), Some(&["Courier".to_string()][..]));
        let child = s.computed("p", &[], None, None, &div);
        assert_eq!(child.font_size, Some(12.0));
        assert_eq!(child.bold, Some(true));
        assert_eq!(child.font_family, div.font_family);
        // the other properties do not inherit
        assert_eq!((child.width, child.height), (None, None));
        assert_eq!((child.break_before, child.break_after, child.display), (None, None, None));
        // an own value beats the inherited one, per property
        let own = s.computed("span", &["c"], None, Some(&inline("font-weight: normal")), &div);
        assert_eq!((own.font_size, own.bold), (Some(9.0), Some(false)));
        assert_eq!(own.font_family, div.font_family);
        // inheritance goes through several levels
        let grand = s.computed("b", &[], None, None, &child);
        assert_eq!(grand.font_size, Some(12.0));
        // the root has nothing to inherit
        assert_eq!(s.computed("p", &[], None, None, &Style::default()), Style::default());
    }

    #[test]
    fn user_agent_sheet() {
        let mut s = Sheet::default();
        s.add(UA_CSS, 1).expect("UA_CSS parses");
        for (tag, pt) in [("h1", 24.0), ("h2", 20.0), ("h3", 16.0), ("h4", 14.0), ("h5", 12.0), ("h6", 11.0)] {
            let r = root(&s, tag, "", None);
            assert_eq!((r.font_size, r.bold), (Some(pt), Some(true)), "{tag}");
        }
        let body = Style { font_size: Some(10.0), ..Style::default() };
        // the UA size beats inheritance; the UA rules lose to any author rule of the element
        let h1 = s.computed("h1", &[], None, None, &body);
        assert_eq!(h1.font_size, Some(24.0));
        s.add("h1 { font-size: 30px } .big { font-size: 40pt }", 1).expect("author");
        assert_eq!(s.computed("h1", &[], None, None, &body).font_size, Some(22.5));
        assert_eq!(s.computed("h1", &["big"], None, None, &body).font_size, Some(40.0));
        assert_eq!(s.computed("h1", &[], None, None, &body).bold, Some(true));
        let pre = s.computed("pre", &[], None, None, &body);
        assert_eq!(pre.font_family.as_deref(), Some(&["monospace".to_string()][..]));
        assert_eq!(pre.font_size, Some(10.0));
        assert_eq!(s.computed("p", &[], None, None, &body).font_size, Some(10.0));
    }

    #[test]
    fn lengths_convert_to_points() {
        for (v, pt) in [
            ("12px", 9.0),
            ("12pt", 12.0),
            ("1pc", 12.0),
            ("25.4mm", 72.0),
            ("2.54cm", 72.0),
            ("1in", 72.0),
            (".5in", 36.0),
            ("10.PX", 7.5),
            ("12PT", 12.0),
            ("+4pt", 4.0),
            ("618pt", 618.0),
            ("824px", 618.0),
        ] {
            let got = inline(&format!("font-size: {v}")).font_size.expect("size");
            assert!((got - pt).abs() < 1e-4, "{v}: {got} != {pt}");
        }
        let st = inline("width: 100px; height: 1in");
        assert_eq!((st.width, st.height), (Some(75.0), Some(72.0)));
        assert_eq!(inline("width: 1px").width, Some(0.75));
        assert_eq!(inline("width: 14400pt").width, Some(14400.0));
        // whitespace around values and names, case-insensitive property names
        assert_eq!(inline("  FONT-SIZE :\n 12pt ;; ").font_size, Some(12.0));
    }

    #[test]
    fn accepted_properties() {
        assert_eq!(inline("font-weight: bold").bold, Some(true));
        assert_eq!(inline("font-weight: BOLD").bold, Some(true));
        assert_eq!(inline("font-weight: normal").bold, Some(false));
        for (w, bold) in [(100, false), (400, false), (500, false), (600, true), (700, true), (900, true)] {
            assert_eq!(inline(&format!("font-weight: {w}")).bold, Some(bold), "{w}");
        }
        let fam = |v: &str| -> Vec<String> {
            inline(&format!("font-family: {v}")).font_family.expect("family").to_vec()
        };
        assert_eq!(fam("Helvetica, Arial, sans-serif"), ["Helvetica", "Arial", "sans-serif"]);
        assert_eq!(fam("\"Times New Roman\", 'My Font' ,monospace"), ["Times New Roman", "My Font", "monospace"]);
        assert_eq!(fam("Courier   New"), ["Courier New"]);
        assert_eq!(fam("\"a;b}c,d\""), ["a;b}c,d"]);
        assert_eq!(fam("\"/*not a comment*/\", x"), ["/*not a comment*/", "x"]);
        for prop in ["page-break-before", "break-before"] {
            for (v, brk) in [("always", true), ("page", true), ("auto", false), ("avoid", false), ("ALWAYS", true)] {
                let st = inline(&format!("{prop}: {v}"));
                assert_eq!((st.break_before, st.break_after), (Some(brk), None), "{prop} {v}");
            }
        }
        for prop in ["page-break-after", "break-after"] {
            for (v, brk) in [("always", true), ("page", true), ("auto", false), ("avoid", false)] {
                let st = inline(&format!("{prop}: {v}"));
                assert_eq!((st.break_before, st.break_after), (None, Some(brk)), "{prop} {v}");
            }
        }
        assert_eq!(inline("display: none").display, Some(Display::Hidden));
        assert_eq!(inline("display: block").display, Some(Display::Block));
        assert_eq!(inline("display: Inline").display, Some(Display::Inline));
        assert_eq!(inline(""), Style::default());
        assert_eq!(inline(" ; ;"), Style::default());
        // the last duplicate declaration wins
        assert_eq!(inline("font-size: 10pt; font-size: 11pt").font_size, Some(11.0));
        // a trailing `;` and no `;` are the same
        assert_eq!(inline("font-size: 10pt;"), inline("font-size: 10pt"));
    }

    #[test]
    fn rejected_properties_by_name() {
        bad_inline("color: red", 1, &["property `color`", "not supported"]);
        bad_inline("margin: 0", 1, &["property `margin`", "paragraph gap"]);
        bad_inline("margin-top: 1px", 1, &["`margin-top`", "paragraph gap"]);
        bad_inline("margin-bottom: 1px", 1, &["`margin-bottom`"]);
        bad_inline("margin-left: 1px", 1, &["`margin-left`"]);
        bad_inline("float: left", 1, &["property `float`"]);
        bad_inline("text-align: left", 1, &["`text-align`"]);
        bad_inline("line-height: 1pt", 1, &["`line-height`"]);
        bad_inline("padding: 1pt", 1, &["`padding`"]);
        bad_inline("background: red", 1, &["`background`"]);
        bad_inline("--x: 1", 1, &["`--x`"]);
        bad_inline("font-size: 10pt; Color: red", 1, &["property `color`"]);
        // an unknown property is rejected before its value is looked at
        bad_inline("color: 50%", 1, &["property `color`"]);
        bad_inline("x:", 1, &["property `x`"]);
        bad_inline("font-size", 1, &["declaration `font-size` has no `:`"]);
        bad_inline("font-size:", 1, &["property `font-size` has no value"]);
        bad_inline(": 1", 1, &["invalid property name"]);
        bad_inline("a b: 1", 1, &["invalid property name"]);
    }

    #[test]
    fn rejected_values_by_name() {
        bad_inline("font-size: 50%", 1, &["unit `%`", "font-size"]);
        bad_inline("font-size: 1.2em", 1, &["unit `em`"]);
        bad_inline("font-size: 2rem", 1, &["unit `rem`"]);
        bad_inline("width: 10vw", 1, &["unit `vw`", "width"]);
        bad_inline("height: 10vh", 1, &["unit `vh`"]);
        bad_inline("font-size: 1ex", 1, &["unit `ex`"]);
        bad_inline("font-size: 12", 1, &["needs a unit"]);
        bad_inline("width: 0.5", 1, &["needs a unit"]);
        bad_inline("font-size: -1px", 1, &["negative"]);
        bad_inline("font-size: large", 1, &["not a length", "`large`"]);
        bad_inline("font-size: calc(1px)", 1, &["not a length"]);
        bad_inline("font-size: 10px 20px", 1, &["single length"]);
        bad_inline("font-size: 0", 1, &["1 to 618 pt"]);
        bad_inline("font-size: 0.5pt", 1, &["1 to 618 pt"]);
        bad_inline("font-size: 619pt", 1, &["1 to 618 pt"]);
        bad_inline("font-size: 1e3pt", 1, &["unit `e3pt`"]);
        bad_inline("font-size: 1.2.3pt", 1, &["unit `.3pt`"]);
        bad_inline("width: 0", 1, &["above 0"]);
        bad_inline("width: 0px", 1, &["above 0"]);
        bad_inline("width: 14401pt", 1, &["14400"]);
        bad_inline("width: 99999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999pt", 1, &["too large"]);
        bad_inline("width: auto", 1, &["not a length", "`auto`"]);
        bad_inline("font-weight: bolder", 1, &["font-weight `bolder`"]);
        bad_inline("font-weight: lighter", 1, &["font-weight `lighter`"]);
        bad_inline("font-weight: 1000", 1, &["out of range"]);
        bad_inline("font-weight: 50", 1, &["out of range"]);
        bad_inline("font-weight: 99999999999999999999", 1, &["out of range"]);
        bad_inline("display: flex", 1, &["display `flex`"]);
        bad_inline("display: inline-block", 1, &["display `inline-block`"]);
        bad_inline("page-break-before: left", 1, &["page-break-before `left`"]);
        bad_inline("break-after: column", 1, &["break-after `column`"]);
        bad_inline("break-before: avoid-page", 1, &["`avoid-page`"]);
        bad_inline("font-size: 10pt !important", 1, &["`!important`", "font-size"]);
        bad_inline("font-size: 10pt ! important", 1, &["`!important`"]);
        bad_inline("font-size: 10pt !x", 1, &["unexpected `!`"]);
        bad_inline("font-size: inherit", 1, &["`inherit`", "font-size"]);
        bad_inline("font-family: INITIAL", 1, &["`initial`"]);
        bad_inline("display: unset", 1, &["`unset`"]);
        bad_inline("font-family: a,,b", 1, &["empty name"]);
        bad_inline("font-family: a,", 1, &["empty name"]);
        bad_inline("font-family: url(x.ttf)", 1, &["font-family name `url(x.ttf)`"]);
        bad_inline("font-family: 12pt", 1, &["not valid"]);
        bad_inline("font-family: \"\"", 1, &["not valid"]);
        bad_inline("font-family: \"a'b\"", 1, &["not valid"]);
        bad_inline("font-family: \"a\" b", 1, &["not valid"]);
        bad_inline("font-family: 'a", 1, &["unterminated string"]);
        bad_inline("font-size: 1pt; }", 1, &["unexpected `}`"]);
        bad_inline("a { }", 1, &["nested"]);
        bad_inline("font-size: 10pt\n;\n\ncolor: red", 4, &["`color`"]);
    }

    #[test]
    fn selectors_rejected_by_name() {
        bad_sheet("p a { }", 1, &["selector `p a`", "combinators"]);
        bad_sheet("p > a { }", 1, &["selector `p > a`", "combinators"]);
        bad_sheet("p>a { }", 1, &["combinators"]);
        bad_sheet("p + a { }", 1, &["combinators"]);
        bad_sheet("p ~ a { }", 1, &["combinators"]);
        bad_sheet("> p { }", 1, &["combinators"]);
        bad_sheet(".a .b { }", 1, &["combinators"]);
        bad_sheet("#a > .b { }", 1, &["combinators"]);
        bad_sheet("a:hover { }", 1, &["selector `a:hover`", "pseudo-classes"]);
        bad_sheet("a::before { }", 1, &["pseudo"]);
        bad_sheet(":root { }", 1, &["pseudo"]);
        bad_sheet("a[href] { }", 1, &["attribute selectors"]);
        bad_sheet("[href] { }", 1, &["attribute selectors"]);
        bad_sheet("* { }", 1, &["universal selector `*`"]);
        bad_sheet("p.note { }", 1, &["selector `p.note`", "compound"]);
        bad_sheet(".a.b { }", 1, &["compound"]);
        bad_sheet("p#x { }", 1, &["compound"]);
        bad_sheet("#x.y { }", 1, &["compound"]);
        bad_sheet("p, a b { }", 1, &["selector `a b`", "combinators"]);
        bad_sheet("p,, a { }", 1, &["empty selector"]);
        bad_sheet(", p { }", 1, &["empty selector"]);
        bad_sheet(". { }", 1, &["invalid selector `.`"]);
        bad_sheet(".1a { }", 1, &["invalid selector"]);
        bad_sheet("1a { }", 1, &["invalid selector"]);
        bad_sheet("<!-- p { } -->", 1, &["invalid selector"]);
        bad_sheet("p$ { }", 1, &["invalid selector `p$`"]);
        bad_sheet("\n\np q { }", 3, &["combinators"]);
    }

    #[test]
    fn at_rules_and_structure_rejected() {
        bad_sheet("@import url(x.css);", 1, &["at-rule `@import`"]);
        bad_sheet("@IMPORT 'x.css';", 1, &["`@import`"]);
        bad_sheet("p { }\n\n@media print { p { } }", 3, &["`@media`"]);
        bad_sheet("@page { size: A4 }", 1, &["`@page`"]);
        bad_sheet("@font-face { }", 1, &["`@font-face`"]);
        bad_sheet("@ { }", 1, &["stray `@`"]);
        bad_sheet("p { font-size: 10pt", 1, &["not closed", "missing `}`"]);
        bad_sheet("p {\n font-size: 10pt;\n\n", 1, &["not closed"]);
        bad_sheet("p { a { } }", 1, &["nested"]);
        bad_sheet("p { } }", 1, &["unexpected `}`"]);
        bad_sheet("p", 1, &["selector `p`", "not followed"]);
        bad_sheet("p; q { }", 1, &["unexpected `;`"]);
        bad_sheet("p { content: \"a\n\" }", 1, &["unterminated string"]);
        bad_sheet("p { font-family: 'a }", 1, &["unterminated string"]);
        bad_sheet("p { /* never closed", 1, &["unterminated comment"]);
        bad_sheet("p { color: red }", 1, &["property `color`"]);
        bad_sheet("p { font-size: 50% }", 1, &["unit `%`"]);
        bad_sheet("p { font-size: 10pt !important }", 1, &["`!important`"]);
        bad_sheet("h1 { margin: 0 }", 1, &["`margin`"]);
    }

    #[test]
    fn errors_carry_html_line_numbers() {
        let mut s = Sheet::default();
        let e = s.add("\np { font-size: 10pt }\n\n@import url(x.css);\n", 10).expect_err("import");
        assert_eq!(e, "line 13: at-rule `@import` is not supported");
        let e = s.add("p {\n font-size: 10pt;\n color: red }", 5).expect_err("color");
        assert!(e.starts_with("line 7: "), "{e}");
        let e = parse_inline("\nfont-size: 10pt;\nfloat: left", 20).expect_err("float");
        assert!(e.starts_with("line 22: ") && e.contains("`float`"), "{e}");
        let e = s.add("p { }\n/* a\nb */ a b { }", 3).expect_err("combinator");
        assert!(e.starts_with("line 5: "), "{e}");
        let e = s.add("/* a\n\n c", 8).expect_err("comment");
        assert!(e.starts_with("line 8: "), "{e}");
        // a failed add changes nothing
        assert_eq!(size(&s, "p", "", None), None);
    }

    #[test]
    fn comments_strings_and_case() {
        let s = sheet("/* c */ P /* d */ , /*\n*/ .Note { /* e */ FONT-SIZE : 12PX /* f */ ; } /* end */");
        assert_eq!(size(&s, "p", "", None), Some(9.0));
        assert_eq!(size(&s, "p", "Note", None), Some(9.0));
        assert_eq!(size(&s, "div", "note", None), None, "class names are case-sensitive");
        assert_eq!(size(&s, "div", "Note", None), Some(9.0));
        // a comment inside a value separates tokens like white space
        bad_inline("font-size: 1/**/0pt", 1, &["single length"]);
        assert_eq!(inline("font-size: /**/ 10pt /**/").font_size, Some(10.0));
    }

    #[test]
    fn selector_limit() {
        let many = |n: usize| (0..n).map(|i| format!(".c{i}")).collect::<Vec<_>>().join(",") + "{}";
        let mut s = Sheet::default();
        s.add(&many(MAX_SELECTORS), 1).expect("limit");
        let e = s.add(".x { }", 1).expect_err("one more");
        assert!(e.contains("more than 1000 selectors"), "{e}");
        let e = Sheet::default().add(&many(MAX_SELECTORS + 1), 7).expect_err("over");
        assert!(e.starts_with("line 7: "), "{e}");
        let mut s = Sheet::default();
        s.add(&many(600), 1).expect("first");
        assert!(s.add(&many(401), 1).is_err());
        s.add(&many(400), 1).expect("exactly the limit");
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const SAMPLE: &str = "/* sample */\nh1, .note, #top { font-size: 14pt; font-weight: bold; font-family: \"Times New Roman\", Helvetica }\np { width: 100px; height: 2in; page-break-before: always; break-after: avoid; display: block }\n.x { font-size: 1pc }\n";

    #[test]
    fn mutation_fuzz_no_panic_no_hang() {
        const DICT: &[&str] = &[
            "{", "}", ";", ":", ",", "/*", "*/", "\"", "'", "\\", "!", "@", "(", ")", "px", "%", "em", "-", ".", "#", " ",
            "\n", "color", "margin", "important", "\u{0}", "é", "@import", " > ", "::", "[", "]", "*", "0", "1e9", "99999999999",
        ];
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let started = Instant::now();
        let mut accepted = 0;
        for iter in 0..8000 {
            let mut b = SAMPLE.as_bytes().to_vec();
            for _ in 0..1 + rng.below(4) {
                if b.is_empty() {
                    break;
                }
                let at = rng.below(b.len());
                match rng.below(4) {
                    0 => b[at] = b"{};:,/*\"'!@ \n.#-9a"[rng.below(18)],
                    1 => {
                        let n = (1 + rng.below(8)).min(b.len() - at);
                        b.drain(at..at + n);
                    }
                    2 => {
                        let t = DICT[rng.below(DICT.len())];
                        b.splice(at..at, t.bytes());
                    }
                    _ => {
                        let n = (1 + rng.below(30)).min(b.len() - at);
                        let chunk = b[at..at + n].to_vec();
                        b.splice(at..at, chunk);
                    }
                }
            }
            let s = String::from_utf8_lossy(&b).into_owned();
            let t0 = Instant::now();
            let mut sh = Sheet::default();
            match sh.add(&s, 1) {
                Ok(()) => {
                    accepted += 1;
                    let _ = sh.computed("h1", &["note", "x"], Some("top"), None, &Style::default());
                }
                Err(e) => assert!(e.starts_with("line "), "{e}"),
            }
            if let Err(e) = parse_inline(&s, 1) {
                assert!(e.starts_with("line "), "{e}");
            }
            assert!(t0.elapsed() < Duration::from_secs(2), "iteration {iter} took {:?}", t0.elapsed());
        }
        assert!(accepted > 0, "no mutation stayed valid; the fuzz is vacuous");
        assert!(started.elapsed() < Duration::from_secs(60), "fuzz took {:?}", started.elapsed());
    }

    #[test]
    fn truncation_at_every_byte_never_panics() {
        for end in 0..=SAMPLE.len() {
            if SAMPLE.is_char_boundary(end) {
                let _ = Sheet::default().add(&SAMPLE[..end], 1);
                let _ = parse_inline(&SAMPLE[..end], 1);
            }
        }
        assert!(Sheet::default().add(SAMPLE, 1).is_ok());
    }

    #[test]
    fn pathological_inputs_are_linear() {
        let cases: Vec<String> = vec![
            "p{".repeat(300_000),
            "/*".repeat(500_000),
            "'".repeat(1_000_000),
            format!("p {{ font-family: {} }}", "a,".repeat(300_000)),
            format!("p {{ font-family: {}", "\"a".repeat(300_000)),
            ";".repeat(1_000_000),
            "p{}".repeat(300_000),
            format!("p {{ {} }}", "font-size: 1pt;".repeat(100_000)),
            "@".repeat(100_000),
        ];
        for (i, c) in cases.iter().enumerate() {
            let t0 = Instant::now();
            let _ = Sheet::default().add(c, 1);
            let _ = parse_inline(c, 1);
            assert!(t0.elapsed() < Duration::from_secs(5), "case {i} took {:?}", t0.elapsed());
        }
    }

    #[test]
    fn many_elements_resolve_fast() {
        let s = sheet(&format!("{} p {{ }}", (0..MAX_SELECTORS - 1).map(|i| format!(".c{i}{{font-size:1pt}}")).collect::<String>()));
        let t0 = Instant::now();
        let parent = Style::default();
        let mut n = 0;
        for i in 0..200_000 {
            let cl = [if i % 2 == 0 { "c1" } else { "c2" }, "c3"];
            n += usize::from(s.computed("p", &cl, None, None, &parent).font_size.is_some());
        }
        assert_eq!(n, 200_000);
        assert!(t0.elapsed() < Duration::from_secs(10), "took {:?}", t0.elapsed());
    }
}
