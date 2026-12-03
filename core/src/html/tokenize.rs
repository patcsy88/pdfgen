//! A strict HTML tokenizer and tree builder for the HTML/CSS adapter (design note
//! `docs/design/html-css.md`, section 1).
//!
//! This is not the HTML5 parsing algorithm. It accepts a well-formed subset and rejects
//! everything else with an error that names the line and the element, attribute or
//! entity:
//!
//! * every non-void element has an explicit end tag and elements nest properly;
//! * attribute values are quoted (a bare attribute such as `checked` is accepted and has
//!   the value `""`); element and attribute names are lowercased; duplicates are errors;
//! * void elements (never have an end tag): `br hr img input meta` and also `area base col
//!   embed link param source track wbr`, so the converter can reject those by name instead
//!   of this module failing with "unclosed element"; `/>` is accepted on void elements and
//!   `svg`, and is an error on anything else;
//! * entities: `&amp; &lt; &gt; &quot; &apos; &nbsp; &copy; &reg; &mdash; &ndash; &hellip;
//!   &lsquo; &rsquo; &ldquo; &rdquo; &bull; &euro; &trade;` and numeric references
//!   (`&#169;`, `&#xA9;`); anything else is an error;
//! * `<!DOCTYPE html>` once, before any content; comments are skipped; `<script>`,
//!   `<template>`, `<?...?>`, `<![CDATA[` and other declarations are errors;
//! * `<style>` content is raw text up to `</style>` and is returned as the element's only
//!   `Text` child (CSS errors are the CSS module's business);
//! * `<svg>...</svg>` is cut out as a balanced fragment (nested `<svg` is counted;
//!   comments and CDATA are skipped) into one `Svg` node, whose `text` is the fragment
//!   source and whose `line` is the line of its `<svg`; its start tag's attributes are
//!   parsed too, so `class`, `id`, `style`, `width` and `height` are available;
//! * limits: nesting depth [`MAX_DEPTH`], [`MAX_ELEMENTS`] elements, [`MAX_INPUT`] bytes,
//!   [`MAX_CLASSES`] names in a `class` attribute, [`MAX_ATTRS`] attributes per element;
//! * control characters other than tab, line feed, carriage return and form feed are
//!   errors; a leading byte order mark is skipped.
//!
//! Text is kept as written, except that entities are decoded and `\r\n` and `\r` become
//! `\n`. Collapsing white space as CSS `white-space: normal` does is the converter's job;
//! [`collapse_ws`] does the collapsing. `&nbsp;` decodes to U+00A0, which is not collapsed.
//!
//! Parsing is iterative (an explicit stack, a flat arena) and linear in the input; the
//! returned [`Tree`] is a `Vec<Node>` indexed by `usize`, so dropping it never recurses.
//!
//! # Usage
//!
//! ```text
//! let tree = tokenize::parse(html)?;            // Err(String): "line N: ..."
//! let root = &tree.nodes[tokenize::ROOT];       // Kind::Document, children in order
//! for &i in &root.children {
//!     let n = &tree.nodes[i];
//!     match n.kind {
//!         Kind::Element => /* n.name, n.attr("id"), n.classes(), n.children */,
//!         Kind::Text => /* n.text */,
//!         Kind::Svg => /* n.text is the fragment, n.line its first line */,
//!         Kind::Document => unreachable!(),
//!     }
//! }
//! ```
//!
//! Every node's `parent` is smaller than its own index, so a depth-first walk needs only a
//! `Vec` stack of indices.

use std::borrow::Cow;

/// Deepest element nesting accepted (a void element or `<svg>` counts as a level).
pub(crate) const MAX_DEPTH: usize = 64;
/// Most elements (including `<svg>` fragments) accepted.
pub(crate) const MAX_ELEMENTS: usize = 200_000;
/// Largest input in bytes.
pub(crate) const MAX_INPUT: usize = 16 * 1024 * 1024;
/// Most names in one `class` attribute.
pub(crate) const MAX_CLASSES: usize = 64;
/// Most attributes on one element (keeps duplicate detection linear overall).
pub(crate) const MAX_ATTRS: usize = 128;
/// Index of the document node in [`Tree::nodes`].
pub(crate) const ROOT: usize = 0;

/// What a [`Node`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The single root, index [`ROOT`]; its children are the top-level nodes.
    Document,
    /// An element: `name`, `attrs`, `children`.
    Element,
    /// Text: `text` (entities decoded, newlines normalized, not collapsed).
    Text,
    /// An `<svg>` fragment: `name` is `svg`, `attrs` are its start tag's, `text` is the
    /// whole fragment from `<svg` to `</svg>`.
    Svg,
}

/// One arena node. `name` is empty and `attrs` are empty except for elements and `Svg`.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub kind: Kind,
    /// Lowercased element name.
    pub name: String,
    /// Lowercased attribute names with decoded values, in source order, without duplicates.
    pub attrs: Vec<(String, String)>,
    /// Text content (`Text`) or fragment source (`Svg`).
    pub text: String,
    /// Indices of the children, in order.
    pub children: Vec<usize>,
    /// Index of the parent (the root is its own parent).
    pub parent: usize,
    /// 1-based line where the node starts.
    pub line: u32,
}

impl Node {
    /// The value of attribute `name` (lowercase), if present.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
    }

    /// The names in the `class` attribute (at most [`MAX_CLASSES`]).
    pub(crate) fn classes(&self) -> std::str::SplitAsciiWhitespace<'_> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }
}

/// A parsed document: an arena whose node [`ROOT`] is the `Document`.
#[derive(Debug, Clone)]
pub(crate) struct Tree {
    pub nodes: Vec<Node>,
}

/// Collapses every run of HTML white space (space, tab, line feed, carriage return, form
/// feed) to one space, as CSS `white-space: normal` does. Does not trim; U+00A0 is not
/// white space here. Borrows when nothing changes.
pub(crate) fn collapse_ws(s: &str) -> Cow<'_, str> {
    let mut prev_ws = false;
    let clean = s.bytes().all(|c| {
        let w = is_ws(c);
        let ok = !w || (c == b' ' && !prev_ws);
        prev_ws = w;
        ok
    });
    if clean {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_ascii() && is_ws(ch as u8) {
            if !prev_ws {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    Cow::Owned(out)
}

/// Parses `html`. Errors are `line N: ...` messages naming the offending element,
/// attribute or entity.
pub(crate) fn parse(html: &str) -> Result<Tree, String> {
    if html.len() > MAX_INPUT {
        return Err(format!(
            "line 1: the input is {} bytes, the limit is {MAX_INPUT} bytes",
            html.len()
        ));
    }
    let b = html.as_bytes();
    if let Some(i) = b.iter().position(|&c| c < 0x20 && !is_ws(c)) {
        return Err(format!(
            "line {}: control character 0x{:02X} is not allowed",
            newlines(&b[..i]) + 1,
            b[i]
        ));
    }
    let pos = if html.starts_with('\u{FEFF}') { 3 } else { 0 };
    let mut p = Parser {
        s: html,
        b,
        pos,
        line: 1,
        counted: 0,
        nodes: vec![node(Kind::Document, String::new(), Vec::new(), String::new(), 1)],
        stack: Vec::new(),
        elements: 0,
        doctype: false,
        content: false,
    };
    p.run()?;
    Ok(Tree { nodes: p.nodes })
}

fn node(kind: Kind, name: String, attrs: Vec<(String, String)>, text: String, line: u32) -> Node {
    Node { kind, name, attrs, text, children: Vec::new(), parent: ROOT, line }
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn is_name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')
}

fn is_attr_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.')
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "br" | "hr"
            | "img"
            | "input"
            | "meta"
            | "area"
            | "base"
            | "col"
            | "embed"
            | "link"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn newlines(b: &[u8]) -> usize {
    b.iter().filter(|&&c| c == b'\n').count()
}

/// Truncates a name or snippet for an error message.
fn short(s: &str) -> String {
    match s.char_indices().nth(40) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

fn trim_ws(mut b: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = b {
        if !is_ws(*first) {
            break;
        }
        b = rest;
    }
    while let [rest @ .., last] = b {
        if !is_ws(*last) {
            break;
        }
        b = rest;
    }
    b
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "copy" => '\u{A9}',
        "reg" => '\u{AE}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "bull" => '\u{2022}',
        "euro" => '\u{20AC}',
        "trade" => '\u{2122}',
        _ => return None,
    })
}

/// `num` is what follows `&#`: `169` or `xA9`. Form feed is accepted, as a literal one is; a carriage return is
/// refused, because a literal one reads as a line feed and a reference must not smuggle in the other reading.
fn numeric_entity(num: &str) -> Result<char, &'static str> {
    let (digits, radix) = match num.strip_prefix(|c| c == 'x' || c == 'X') {
        Some(h) => (h, 16),
        None => (num, 10),
    };
    let invalid = "invalid character reference";
    let c = u32::from_str_radix(digits, radix).ok().and_then(char::from_u32).ok_or(invalid)?;
    if c == '\r' {
        return Err("carriage return character reference (write a line break; a literal CR reads as LF)");
    }
    let bad = (c < ' ' && !matches!(c, '\t' | '\n' | '\x0c'))
        || ('\u{7F}'..='\u{9F}').contains(&c)
        || c == '\u{FFFE}'
        || c == '\u{FFFF}';
    if bad {
        Err(invalid)
    } else {
        Ok(c)
    }
}

struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    self_closing: bool,
    /// Offset just past the `>`.
    end: usize,
}

#[derive(Clone, Copy)]
enum Class {
    Svg,
    Style,
    Void,
    Open,
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
    line: usize,
    counted: usize,
    nodes: Vec<Node>,
    /// Indices of the open elements, outermost first.
    stack: Vec<usize>,
    elements: usize,
    doctype: bool,
    /// An element or non-white-space text has been seen.
    content: bool,
}

impl<'a> Parser<'a> {
    fn err(&self, pos: usize, msg: impl AsRef<str>) -> String {
        let p = pos.min(self.b.len());
        format!("line {}: {}", newlines(&self.b[..p]) + 1, msg.as_ref())
    }

    /// Line of `p`; calls must come with non-decreasing `p`.
    fn line_at(&mut self, p: usize) -> u32 {
        let p = p.min(self.b.len());
        if p > self.counted {
            self.line += newlines(&self.b[self.counted..p]);
            self.counted = p;
        }
        u32::try_from(self.line).unwrap_or(u32::MAX)
    }

    fn scan(&self, mut p: usize, f: fn(u8) -> bool) -> usize {
        while self.b.get(p).is_some_and(|&c| f(c)) {
            p += 1;
        }
        p
    }

    fn skip_ws(&self, p: usize) -> usize {
        self.scan(p, is_ws)
    }

    fn push(&mut self, parent: usize, mut n: Node) -> usize {
        let idx = self.nodes.len();
        n.parent = parent;
        self.nodes.push(n);
        self.nodes[parent].children.push(idx);
        idx
    }

    fn append_text(&mut self, text: &str, line: u32) {
        if text.is_empty() {
            return;
        }
        let parent = self.stack.last().copied().unwrap_or(ROOT);
        if let Some(&last) = self.nodes[parent].children.last() {
            if self.nodes[last].kind == Kind::Text {
                self.nodes[last].text.push_str(text);
                return;
            }
        }
        self.push(parent, node(Kind::Text, String::new(), Vec::new(), text.to_string(), line));
    }

    fn run(&mut self) -> Result<(), String> {
        while self.pos < self.b.len() {
            if self.b[self.pos] == b'<' {
                self.markup()?;
            } else {
                self.text()?;
            }
        }
        if let Some(&top) = self.stack.last() {
            let n = &self.nodes[top];
            let name = short(&n.name);
            return Err(format!(
                "line {}: unclosed element <{name}>: no </{name}> before the end of the input",
                n.line
            ));
        }
        Ok(())
    }

    fn text(&mut self) -> Result<(), String> {
        let s: &'a str = self.s;
        let start = self.pos;
        let end = s[start..].find('<').map_or(s.len(), |i| start + i);
        let raw = &s[start..end];
        let line = self.line_at(start);
        if raw.bytes().any(|c| !is_ws(c)) {
            self.content = true;
        }
        let text = self.decode(raw, start)?;
        self.append_text(&text, line);
        self.pos = end;
        Ok(())
    }

    /// Decodes entities and normalizes newlines of `raw`, which starts at offset `base`.
    fn decode(&self, raw: &'a str, base: usize) -> Result<Cow<'a, str>, String> {
        let b = raw.as_bytes();
        if !b.iter().any(|&c| c == b'&' || c == b'\r') {
            return Ok(Cow::Borrowed(raw));
        }
        let mut out = String::with_capacity(raw.len());
        let (mut i, mut copied) = (0, 0);
        while i < b.len() {
            match b[i] {
                b'&' => {
                    out.push_str(&raw[copied..i]);
                    let (c, n) = self.entity(&raw[i..], base + i)?;
                    out.push(c);
                    i += n;
                    copied = i;
                }
                b'\r' => {
                    out.push_str(&raw[copied..i]);
                    out.push('\n');
                    i += if b.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                    copied = i;
                }
                _ => i += 1,
            }
        }
        out.push_str(&raw[copied..]);
        Ok(Cow::Owned(out))
    }

    /// `rest` starts with `&`, at offset `at`. Returns the character and the bytes used.
    fn entity(&self, rest: &str, at: usize) -> Result<(char, usize), String> {
        let b = rest.as_bytes();
        let mut j = 1;
        while j < b.len() && j <= 12 && (b[j].is_ascii_alphanumeric() || b[j] == b'#') {
            j += 1;
        }
        if j == 1 {
            return Err(self.err(at, "bare `&` (write `&amp;`)"));
        }
        if b.get(j) != Some(&b';') {
            return Err(self.err(at, format!("entity `{}` is missing its `;`", &rest[..j])));
        }
        let name = &rest[1..j];
        if let Some(num) = name.strip_prefix('#') {
            return match numeric_entity(num) {
                Ok(c) => Ok((c, j + 1)),
                Err(why) => Err(self.err(at, format!("{why} `&{name};`"))),
            };
        }
        match named_entity(name) {
            Some(c) => Ok((c, j + 1)),
            None => Err(self.err(at, format!("unknown entity `&{name};`"))),
        }
    }

    fn markup(&mut self) -> Result<(), String> {
        let p = self.pos;
        if self.b[p..].starts_with(b"<!--") {
            return match self.s[p + 4..].find("-->") {
                Some(i) => {
                    self.pos = p + 4 + i + 3;
                    Ok(())
                }
                None => Err(self.err(p, "unterminated comment")),
            };
        }
        match self.b.get(p + 1) {
            Some(b'!') => self.declaration(),
            Some(b'?') => Err(self.err(p, "processing instructions (`<?...?>`) are not supported")),
            Some(b'/') => self.end_tag(),
            Some(c) if c.is_ascii_alphabetic() => self.open(),
            _ => Err(self.err(p, "stray `<` (write `&lt;` for a literal less-than sign)")),
        }
    }

    fn declaration(&mut self) -> Result<(), String> {
        let p = self.pos;
        let rest = &self.b[p..];
        if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case(b"<!doctype") {
            let end = match self.s[p..].find('>') {
                Some(i) => p + i,
                None => return Err(self.err(p, "unterminated <!DOCTYPE>")),
            };
            let inner = &self.b[p + 9..end];
            let ok = inner.first().is_some_and(|&c| is_ws(c))
                && trim_ws(inner).eq_ignore_ascii_case(b"html");
            if !ok {
                return Err(self.err(
                    p,
                    format!(
                        "only `<!DOCTYPE html>` is supported, found `{}`",
                        short(&self.s[p..=end])
                    ),
                ));
            }
            if self.doctype {
                return Err(self.err(p, "second <!DOCTYPE>: a document has at most one"));
            }
            if self.content {
                return Err(self.err(p, "<!DOCTYPE> after the start of the document"));
            }
            self.doctype = true;
            self.pos = end + 1;
            Ok(())
        } else if rest.starts_with(b"<![CDATA[") {
            Err(self.err(p, "CDATA sections are not supported"))
        } else {
            let shown = short(&self.s[p..]);
            let shown = shown.split('>').next().unwrap_or("");
            Err(self.err(p, format!("unsupported declaration `{shown}`")))
        }
    }

    fn end_tag(&mut self) -> Result<(), String> {
        let p = self.pos;
        let ns = p + 2;
        let ne = self.scan(ns, is_name_byte);
        if ne == ns || !self.b[ns].is_ascii_alphabetic() {
            return Err(self.err(p, "malformed end tag"));
        }
        let name = self.s[ns..ne].to_ascii_lowercase();
        let q = self.skip_ws(ne);
        if self.b.get(q) != Some(&b'>') {
            return Err(self.err(p, format!("malformed end tag </{}>: expected `>`", short(&name))));
        }
        if is_void(&name) {
            return Err(self.err(p, format!("void element <{name}> has no end tag")));
        }
        match self.stack.last() {
            None => {
                return Err(self.err(
                    p,
                    format!("unexpected end tag </{}>: no element is open", short(&name)),
                ));
            }
            Some(&top) => {
                let n = &self.nodes[top];
                if n.name != name {
                    return Err(self.err(
                        p,
                        format!(
                            "end tag </{}> does not match <{}> opened at line {}",
                            short(&name),
                            short(&n.name),
                            n.line
                        ),
                    ));
                }
            }
        }
        self.stack.pop();
        self.pos = q + 1;
        Ok(())
    }

    /// Parses the start tag at `self.pos` (attributes included); does not move `pos`.
    fn open_tag(&self) -> Result<Tag, String> {
        let start = self.pos;
        let ns = start + 1;
        let ne = self.scan(ns, is_name_byte);
        let name = self.s[ns..ne].to_ascii_lowercase();
        if name == "script" || name == "template" {
            return Err(self.err(start, format!("<{name}> is not supported")));
        }
        let shown = short(&name);
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut p = ne;
        let self_closing;
        loop {
            let q = self.skip_ws(p);
            let had_ws = q > p;
            p = q;
            match self.b.get(p) {
                None => return Err(self.err(start, format!("unterminated tag <{shown}>"))),
                Some(b'>') => {
                    p += 1;
                    self_closing = false;
                    break;
                }
                Some(b'/') => {
                    if self.b.get(p + 1) == Some(&b'>') {
                        p += 2;
                        self_closing = true;
                        break;
                    }
                    return Err(self.err(p, format!("stray `/` in <{shown}>")));
                }
                Some(_) => {}
            }
            if !had_ws {
                return Err(self.err(p, format!("expected white space before an attribute of <{shown}>")));
            }
            let an = self.scan(p, is_attr_byte);
            if an == p {
                let ch = self.s[p..].chars().next().unwrap_or(' ');
                return Err(self.err(p, format!("invalid character {ch:?} in <{shown}>")));
            }
            let aname = self.s[p..an].to_ascii_lowercase();
            if attrs.len() >= MAX_ATTRS {
                return Err(self.err(p, format!("<{shown}> has more than {MAX_ATTRS} attributes")));
            }
            if attrs.iter().any(|a| a.0 == aname) {
                return Err(self.err(p, format!("duplicate attribute `{}` on <{shown}>", short(&aname))));
            }
            let q = self.skip_ws(an);
            let value = if self.b.get(q) == Some(&b'=') {
                let v = self.skip_ws(q + 1);
                match self.b.get(v) {
                    Some(&quote @ (b'"' | b'\'')) => {
                        let vs = v + 1;
                        match self.s[vs..].find(quote as char) {
                            None => {
                                return Err(self.err(
                                    p,
                                    format!("attribute `{}` of <{shown}> has an unterminated value", short(&aname)),
                                ));
                            }
                            Some(i) => {
                                let val = self.decode(&self.s[vs..vs + i], vs)?;
                                p = vs + i + 1;
                                val.into_owned()
                            }
                        }
                    }
                    _ => {
                        return Err(self.err(
                            p,
                            format!("attribute `{}` of <{shown}> must have a quoted value", short(&aname)),
                        ));
                    }
                }
            } else {
                p = an;
                String::new()
            };
            if aname == "class" {
                let n = value.split_ascii_whitespace().count();
                if n > MAX_CLASSES {
                    return Err(self.err(
                        p,
                        format!("attribute `class` of <{shown}> lists {n} names; at most {MAX_CLASSES} are supported"),
                    ));
                }
            }
            attrs.push((aname, value));
        }
        Ok(Tag { name, attrs, self_closing, end: p })
    }

    fn open(&mut self) -> Result<(), String> {
        let start = self.pos;
        let line = self.line_at(start);
        let tag = self.open_tag()?;
        self.content = true;
        let shown = short(&tag.name);
        if self.stack.len() >= MAX_DEPTH {
            return Err(self.err(start, format!("<{shown}> is nested deeper than {MAX_DEPTH} levels")));
        }
        if self.elements >= MAX_ELEMENTS {
            return Err(self.err(start, format!("more than {MAX_ELEMENTS} elements (at <{shown}>)")));
        }
        self.elements += 1;
        let parent = self.stack.last().copied().unwrap_or(ROOT);
        let class = match tag.name.as_str() {
            "svg" => Class::Svg,
            "style" if !tag.self_closing => Class::Style,
            n if is_void(n) => Class::Void,
            _ => Class::Open,
        };
        match class {
            Class::Svg => {
                let end = self.svg_end(start, &tag)?;
                let text = self.s[start..end].to_string();
                self.push(parent, node(Kind::Svg, tag.name, tag.attrs, text, line));
                self.pos = end;
            }
            Class::Style => {
                let (text_end, end) = self.style_end(start, tag.end)?;
                let text_line = self.line_at(tag.end);
                let el = self.push(parent, node(Kind::Element, tag.name, tag.attrs, String::new(), line));
                if text_end > tag.end {
                    let raw = self.s[tag.end..text_end].to_string();
                    self.push(el, node(Kind::Text, String::new(), Vec::new(), raw, text_line));
                }
                self.pos = end;
            }
            Class::Void => {
                self.push(parent, node(Kind::Element, tag.name, tag.attrs, String::new(), line));
                self.pos = tag.end;
            }
            Class::Open => {
                if tag.self_closing {
                    return Err(self.err(
                        start,
                        format!("self-closing <{shown}/> is only allowed on void elements and svg (write <{shown}></{shown}>)"),
                    ));
                }
                let end = tag.end;
                let idx = self.push(parent, node(Kind::Element, tag.name, tag.attrs, String::new(), line));
                self.stack.push(idx);
                self.pos = end;
            }
        }
        Ok(())
    }

    /// For a `<style>` whose start tag ends at `from`: (end of the raw text, end of `</style>`).
    fn style_end(&self, start: usize, from: usize) -> Result<(usize, usize), String> {
        let mut from = from;
        loop {
            let at = match self.s[from..].find('<') {
                Some(i) => from + i,
                None => {
                    return Err(self.err(
                        start,
                        "unclosed element <style>: no </style> before the end of the input",
                    ));
                }
            };
            if self.b[at..].len() >= 7 && self.b[at..at + 7].eq_ignore_ascii_case(b"</style") {
                let q = self.skip_ws(at + 7);
                if self.b.get(q) == Some(&b'>') {
                    return Ok((at, q + 1));
                }
            }
            from = at + 1;
        }
    }

    /// Offset just past the `</svg>` that balances the `<svg` at `start`.
    fn svg_end(&self, start: usize, tag: &Tag) -> Result<usize, String> {
        if tag.self_closing {
            return Ok(tag.end);
        }
        let unclosed = || self.err(start, "unclosed element <svg>: no matching </svg>");
        let mut depth = 1usize;
        let mut from = tag.end;
        loop {
            let at = match self.s[from..].find('<') {
                Some(i) => from + i,
                None => return Err(unclosed()),
            };
            let rest = &self.b[at..];
            if rest.starts_with(b"<!--") {
                from = match self.s[at + 4..].find("-->") {
                    Some(i) => at + 4 + i + 3,
                    None => return Err(unclosed()),
                };
            } else if rest.starts_with(b"<![CDATA[") {
                from = match self.s[at + 9..].find("]]>") {
                    Some(i) => at + 9 + i + 3,
                    None => return Err(unclosed()),
                };
            } else if rest.len() >= 6 && rest[..5].eq_ignore_ascii_case(b"</svg") {
                let q = self.skip_ws(at + 5);
                if self.b.get(q) == Some(&b'>') {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(q + 1);
                    }
                    from = q + 1;
                } else {
                    from = at + 1;
                }
            } else if rest.len() >= 5
                && rest[..4].eq_ignore_ascii_case(b"<svg")
                && (is_ws(rest[4]) || rest[4] == b'/' || rest[4] == b'>')
            {
                match self.tag_end(at) {
                    Some((end, self_closing)) => {
                        if !self_closing {
                            depth += 1;
                        }
                        from = end;
                    }
                    None => return Err(unclosed()),
                }
            } else {
                from = at + 1;
            }
        }
    }

    /// End of the tag starting at `at` (past the `>`, quoted values skipped) and whether it
    /// is self-closing.
    fn tag_end(&self, at: usize) -> Option<(usize, bool)> {
        let mut quote: Option<u8> = None;
        for i in at + 1..self.b.len() {
            let c = self.b[i];
            match quote {
                Some(q) => {
                    if c == q {
                        quote = None;
                    }
                }
                None => match c {
                    b'"' | b'\'' => quote = Some(c),
                    b'>' => return Some((i + 1, self.b[i - 1] == b'/')),
                    _ => {}
                },
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn ok(s: &str) -> Tree {
        let t = parse(s).unwrap_or_else(|e| panic!("{e}\n{s}"));
        check_tree(&t);
        t
    }

    fn bad(s: &str, want: &[&str]) -> String {
        match parse(s) {
            Ok(_) => panic!("accepted: {s}"),
            Err(e) => {
                for w in want {
                    assert!(e.contains(w), "error `{e}` lacks `{w}` for {s}");
                }
                e
            }
        }
    }

    /// Structural invariants of an arena the converter relies on.
    fn check_tree(t: &Tree) {
        assert_eq!(t.nodes[ROOT].kind, Kind::Document);
        let mut seen = 1;
        let mut depth = vec![0usize; t.nodes.len()];
        let mut elements = 0;
        for (i, n) in t.nodes.iter().enumerate() {
            assert!(n.line >= 1);
            if i > 0 {
                assert!(n.parent < i, "parent {} of node {i}", n.parent);
                depth[i] = depth[n.parent] + 1;
                if n.kind != Kind::Text {
                    assert!(depth[i] <= MAX_DEPTH);
                    elements += 1;
                }
            }
            for &c in &n.children {
                assert!(c > i && c < t.nodes.len());
                assert_eq!(t.nodes[c].parent, i);
                seen += 1;
            }
            match n.kind {
                Kind::Text => assert!(n.children.is_empty() && !n.text.is_empty()),
                Kind::Svg => assert!(n.children.is_empty() && n.name == "svg"),
                _ => {}
            }
        }
        assert_eq!(seen, t.nodes.len());
        assert!(elements <= MAX_ELEMENTS);
    }

    fn kids(t: &Tree, i: usize) -> Vec<usize> {
        t.nodes[i].children.clone()
    }

    fn find<'a>(t: &'a Tree, name: &str) -> &'a Node {
        t.nodes
            .iter()
            .find(|n| n.kind != Kind::Text && n.name == name)
            .unwrap_or_else(|| panic!("no <{name}>"))
    }

    const PAGE: &str = "<!DOCTYPE html>\n<html lang=\"en\">\n<head><meta charset=\"utf-8\"><title>T &amp; U</title>\n<style>\np > a { color: red }\n</style></head>\n<body>\n<!-- a comment -->\n<h1 id=\"top\" class=\"a  b\">Hi&nbsp;there</h1>\n<p>one<br>two &mdash; &#169; &#x20AC; é</p>\n<svg width=\"10\" height=\"10\"><g><svg><rect/></svg></g></svg>\n<ul><li>x</li></ul>\n<table><tr><td>é</td></tr></table>\n<input type='checkbox' checked>\n</body>\n</html>\n";

    #[test]
    fn well_formed_page() {
        let t = ok(PAGE);
        let html = find(&t, "html");
        assert_eq!(html.attr("lang"), Some("en"));
        assert_eq!(html.line, 2);
        let head = find(&t, "head");
        assert_eq!(head.line, 3);
        let names: Vec<&str> = head
            .children
            .iter()
            .filter(|&&c| t.nodes[c].kind == Kind::Element)
            .map(|&c| t.nodes[c].name.as_str())
            .collect();
        assert_eq!(names, ["meta", "title", "style"]);
        assert_eq!(find(&t, "meta").attr("charset"), Some("utf-8"));
        let title = find(&t, "title");
        assert_eq!(t.nodes[title.children[0]].text, "T & U");
        let h1 = find(&t, "h1");
        assert_eq!(h1.line, 9);
        assert_eq!(h1.attr("id"), Some("top"));
        assert_eq!(h1.classes().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(t.nodes[h1.children[0]].text, "Hi\u{A0}there");
        let p = find(&t, "p");
        let parts: Vec<(Kind, &str)> = p
            .children
            .iter()
            .map(|&c| (t.nodes[c].kind, t.nodes[c].text.as_str()))
            .collect();
        assert_eq!(
            parts,
            [
                (Kind::Text, "one"),
                (Kind::Element, ""),
                (Kind::Text, "two \u{2014} \u{A9} \u{20AC} \u{e9}")
            ]
        );
        assert_eq!(t.nodes[p.children[1]].name, "br");
        let input = find(&t, "input");
        assert_eq!(input.attr("type"), Some("checkbox"));
        assert_eq!(input.attr("checked"), Some(""));
        assert_eq!(input.attr("missing"), None);
    }

    #[test]
    fn names_are_lowercased_and_fragments_work() {
        let t = ok("<P ID=\"x\" Class='Y'>Hi</P><DIV></DIV>");
        let root = kids(&t, ROOT);
        assert_eq!(root.len(), 2);
        assert_eq!(t.nodes[root[0]].name, "p");
        assert_eq!(t.nodes[root[0]].attr("id"), Some("x"));
        assert_eq!(t.nodes[root[0]].attr("class"), Some("Y"));
        assert_eq!(t.nodes[root[1]].name, "div");
        // plain text at the top level and an empty document are fine
        assert_eq!(ok("just text").nodes.len(), 2);
        assert_eq!(ok("").nodes.len(), 1);
        assert_eq!(ok("\u{FEFF}<p></p>").nodes.len(), 2);
    }

    #[test]
    fn void_elements() {
        let t = ok("<p>a<br>b<br/>c<hr><img src=\"x\" alt=\"\"/><input name=\"n\"><meta charset=\"x\"></p>");
        let p = find(&t, "p");
        let names: Vec<&str> = p.children.iter().map(|&c| t.nodes[c].name.as_str()).collect();
        assert_eq!(names, ["", "br", "", "br", "", "hr", "img", "input", "meta"].map(String::from));
        for n in &t.nodes {
            if n.kind == Kind::Element && is_void(&n.name) {
                assert!(n.children.is_empty());
            }
        }
        // link and friends are void so that the converter can reject them by name
        let t = ok("<link rel=\"stylesheet\" href=\"a.css\"><p></p>");
        assert_eq!(find(&t, "link").attr("href"), Some("a.css"));
        bad("<p>a</br></p>", &["line 1", "void element <br>"]);
        bad("<br></br>", &["void element <br>"]);
        bad("<p/>", &["line 1", "self-closing <p/>"]);
        bad("<div />", &["self-closing <div/>"]);
        bad("<style/>", &["self-closing <style/>"]);
    }

    #[test]
    fn attributes() {
        let t = ok("<a href=\"x?a=1&amp;b=2\" title='say \"hi\"' data-k = \"v\" hidden>t</a>");
        let a = find(&t, "a");
        assert_eq!(a.attr("href"), Some("x?a=1&b=2"));
        assert_eq!(a.attr("title"), Some("say \"hi\""));
        assert_eq!(a.attr("data-k"), Some("v"));
        assert_eq!(a.attr("hidden"), Some(""));
        // `>` and newline inside a quoted value
        let t = ok("<a title=\"a>b\nc\">t</a>");
        assert_eq!(find(&t, "a").attr("title"), Some("a>b\nc"));
        let e = bad("<p>\n<a href=x>t</a></p>", &["line 2", "attribute `href`", "<a>", "quoted"]);
        assert!(!e.contains("line 1"));
        bad("<a href=\"x>t</a>", &["line 1", "`href`", "unterminated"]);
        bad("<a href=>t</a>", &["`href`", "quoted"]);
        bad("<a href=\"x\"title=\"y\">", &["white space", "<a>"]);
        bad("<a href=\"x\" href=\"y\">t</a>", &["duplicate attribute `href`", "<a>"]);
        bad("<a \"x\">t</a>", &["invalid character", "<a>"]);
        bad("<a b/c>t</a>", &["stray `/`"]);
        bad("<a b", &["unterminated tag <a>"]);
        let many: String = (0..=MAX_ATTRS).map(|i| format!(" a{i}=\"\"")).collect();
        bad(&format!("<p{many}></p>"), &["more than 128 attributes", "<p>"]);
    }

    #[test]
    fn class_limit() {
        let names = |n: usize| (0..n).map(|i| format!("c{i}")).collect::<Vec<_>>().join(" ");
        let t = ok(&format!("<p class=\"{}\"></p>", names(64)));
        assert_eq!(find(&t, "p").classes().count(), 64);
        bad(&format!("<p class=\"{}\"></p>", names(65)), &["line 1", "`class`", "65 names", "<p>"]);
    }

    #[test]
    fn errors_have_line_and_name() {
        bad("<div>\n<p>\ntext\n</div>", &["line 4", "</div>", "<p>", "opened at line 2"]);
        bad("<div>\n<p>text</p>\n", &["line 1", "unclosed element <div>"]);
        bad("<p>a</p>\n\n</p>", &["line 3", "unexpected end tag </p>"]);
        bad("<ul><li>a</ul>", &["line 1", "</ul>", "<li>"]);
        bad("<p>\n\n&bogus; x</p>", &["line 3", "unknown entity `&bogus;`"]);
        bad("<p>a &amp b</p>", &["line 1", "`&amp`", "`;`"]);
        bad("<p>a & b</p>", &["bare `&`"]);
        bad("<p>\n&#xD800;</p>", &["line 2", "`&#xD800;`"]);
        bad("<p>a\n<script>x</script></p>", &["line 2", "<script>"]);
        bad("<template></template>", &["<template>"]);
        bad("<script src=x></script>", &["<script>"]);
        bad("<!DOCTYPE html>\n<!DOCTYPE html>\n<p></p>", &["line 2", "second <!DOCTYPE>"]);
        bad("<p></p><!DOCTYPE html>", &["<!DOCTYPE> after"]);
        bad("<!DOCTYPE html PUBLIC \"x\">", &["only `<!DOCTYPE html>`"]);
        bad("<!DOCTYPE>", &["only `<!DOCTYPE html>`"]);
        bad("<!DOCTYPE html", &["unterminated <!DOCTYPE>"]);
        bad("a\n<!-- never closed", &["line 2", "unterminated comment"]);
        bad("<?xml version=\"1.0\"?>", &["processing instruction"]);
        bad("<![CDATA[x]]>", &["CDATA"]);
        bad("<!ELEMENT x>", &["unsupported declaration"]);
        bad("a < b", &["stray `<`"]);
        bad("<p>a</p >x<", &["stray `<`"]);
        bad("<p>a</p >x</", &["malformed end tag"]);
        bad("</p x>", &["malformed end tag </p>"]);
        bad("</>", &["malformed end tag"]);
        bad("<p>\u{1}</p>", &["line 1", "control character 0x01"]);
        bad("<p>\n\0</p>", &["line 2", "0x00"]);
        assert!(parse("<p>a</p >").is_ok());
    }

    #[test]
    fn style_raw_region() {
        let src = "<style type=\"text/css\">\n/* <b> & &foo; */\np > a::before { content: \"</b>\"; }\n</STYLE >\n<p></p>";
        let t = ok(src);
        let style = find(&t, "style");
        assert_eq!(style.attr("type"), Some("text/css"));
        assert_eq!(style.children.len(), 1);
        let text = &t.nodes[style.children[0]];
        assert_eq!(text.kind, Kind::Text);
        assert_eq!(text.text, "\n/* <b> & &foo; */\np > a::before { content: \"</b>\"; }\n");
        assert_eq!(text.line, 1);
        // the line of the CSS text is where its first byte is
        let t = ok("<p>x</p>\n\n<style>\n@import url(x.css);\n</style>");
        let style = find(&t, "style");
        let text = &t.nodes[style.children[0]];
        assert_eq!(text.line, 3);
        assert_eq!(text.text, "\n@import url(x.css);\n");
        // an empty style has no text node; a `</styles>` does not end it
        assert!(find(&ok("<style></style>"), "style").children.is_empty());
        let t = ok("<style>a</styles>b</style>");
        assert_eq!(t.nodes[find(&t, "style").children[0]].text, "a</styles>b");
        bad("<p></p>\n<style>a { }\n", &["line 2", "unclosed element <style>"]);
        bad("<style>a</style x>", &["unclosed element <style>"]);
    }

    #[test]
    fn svg_fragment() {
        let src = "<p>a</p>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"50\" class=\"k\" style=\"width: 20px\">\n<g><svg viewBox=\"0 0 1 1\"><!-- </svg> --><rect/></svg><svg/></g>\n<text>a &lt; <![CDATA[ </svg> ]]></text>\n</SVG>\n<p>b</p>";
        let t = ok(src);
        let svg = t.nodes.iter().find(|n| n.kind == Kind::Svg).expect("svg");
        assert_eq!(svg.line, 2);
        assert_eq!(svg.attr("width"), Some("50"));
        assert_eq!(svg.attr("style"), Some("width: 20px"));
        assert_eq!(svg.classes().collect::<Vec<_>>(), ["k"]);
        assert!(svg.text.starts_with("<svg xmlns"));
        assert!(svg.text.ends_with("</SVG>"));
        assert!(svg.text.contains("<rect/></svg><svg/></g>"));
        // the second paragraph is parsed after the fragment
        let root = kids(&t, ROOT);
        let last = &t.nodes[*root.last().expect("child")];
        assert_eq!(last.name, "p");
        assert_eq!(last.line, 6);
        let t = ok("<svg width=\"1\"/>x");
        assert_eq!(kids(&t, ROOT).len(), 2);
        // a `>` inside a quoted attribute of a nested svg does not end its tag
        let t = ok("<svg><svg a=\"/>\"></svg></svg>");
        assert_eq!(t.nodes[1].text, "<svg><svg a=\"/>\"></svg></svg>");
        bad("<p></p>\n<svg><svg></svg>", &["line 2", "unclosed element <svg>"]);
        bad("<svg><!-- </svg>", &["unclosed element <svg>"]);
        bad("<svg><svg a=\"x></svg></svg>", &["unclosed element <svg>"]);
        bad("</svg>", &["unexpected end tag </svg>"]);
        bad("<svg width=10></svg>", &["`width`", "quoted"]);
    }

    #[test]
    fn entity_forms() {
        let text = |s: &str| {
            let t = ok(&format!("<p>{s}</p>"));
            t.nodes[find(&t, "p").children[0]].text.clone()
        };
        assert_eq!(text("&amp;&lt;&gt;&quot;&apos;"), "&<>\"'");
        assert_eq!(
            text("&nbsp;&copy;&reg;&mdash;&ndash;&hellip;&lsquo;&rsquo;&ldquo;&rdquo;&bull;&euro;&trade;"),
            "\u{A0}\u{A9}\u{AE}\u{2014}\u{2013}\u{2026}\u{2018}\u{2019}\u{201C}\u{201D}\u{2022}\u{20AC}\u{2122}"
        );
        assert_eq!(text("&#65;&#x41;&#X41;&#x1F600;&#9;"), "AAA\u{1F600}\t");
        assert_eq!(text("a&#12;b&#xC;c"), "a\u{c}b\u{c}c");
        assert_eq!(text("a\u{c}b"), "a\u{c}b", "a literal form feed reads as its reference does");
        assert_eq!(text("&#38;amp;"), "&amp;");
        assert_eq!(text("a\r\nb\rc"), "a\nb\nc");
        for e in ["&AMP;", "&Amp;", "&eacute;", "&;", "&#;", "&#x;", "&#xZZ;", "&#0;", "&#x110000;", "&#1;", "&#128;", "&#99999999999;", "&#xFFFE;", "&#-1;", "&#13;", "&#xD;", "&#XD;"] {
            let msg = bad(&format!("<p>\n{e}</p>"), &["line 2"]);
            assert!(msg.contains("entity") || msg.contains("character reference") || msg.contains("`&`"), "{msg}");
        }
        bad("<p title=\"&nope;\"></p>", &["unknown entity `&nope;`"]);
        bad("<p>&aaaaaaaaaaaaaaaaaaaaaaaa;</p>", &["missing its `;`"]);
    }

    #[test]
    fn collapse() {
        assert_eq!(collapse_ws("a b"), "a b");
        assert!(matches!(collapse_ws("a b c"), Cow::Borrowed(_)));
        assert_eq!(collapse_ws("  a \n\t b\r\n\x0c c  "), " a b c ");
        assert_eq!(collapse_ws("a\u{A0}\u{A0} b"), "a\u{A0}\u{A0} b");
        assert_eq!(collapse_ws("\n"), " ");
        assert_eq!(collapse_ws(""), "");
        assert_eq!(collapse_ws("é  é"), "é é");
    }

    #[test]
    fn whitespace_text_is_kept_raw() {
        let t = ok("<ul>\n  <li>a</li>\n</ul>");
        let ul = find(&t, "ul");
        let texts: Vec<&str> = ul
            .children
            .iter()
            .filter(|&&c| t.nodes[c].kind == Kind::Text)
            .map(|&c| t.nodes[c].text.as_str())
            .collect();
        assert_eq!(texts, ["\n  ", "\n"]);
        // text on both sides of a comment is one node
        let t = ok("<p>a<!-- x -->b</p>");
        assert_eq!(find(&t, "p").children.len(), 1);
        assert_eq!(t.nodes[find(&t, "p").children[0]].text, "ab");
    }

    fn nested(n: usize, inner: &str) -> String {
        format!("{}{inner}{}", "<div>".repeat(n), "</div>".repeat(n))
    }

    #[test]
    fn depth_limit() {
        let t = ok(&nested(64, ""));
        assert_eq!(t.nodes.len(), 65);
        bad(&nested(65, ""), &["line 1", "<div>", "deeper than 64"]);
        // a void element or svg at level 65 is also too deep
        ok(&nested(63, "<br>"));
        bad(&nested(64, "<br>"), &["<br>", "deeper than 64"]);
        bad(&nested(64, "<svg></svg>"), &["<svg>", "deeper than 64"]);
        ok(&nested(63, "<svg></svg>"));
        // deep unclosed input fails fast instead of recursing
        bad(&"<div>".repeat(1_000_000), &["deeper than 64"]);
        // the tree is dropped without recursion
        drop(ok(&nested(64, "text")));
    }

    #[test]
    fn element_and_input_limits() {
        let t = ok(&"<br>".repeat(MAX_ELEMENTS));
        assert_eq!(t.nodes.len(), MAX_ELEMENTS + 1);
        bad(&"<br>".repeat(MAX_ELEMENTS + 1), &["more than 200000 elements"]);
        // svg and style count as elements
        let mut s = "<br>".repeat(MAX_ELEMENTS - 1);
        s.push_str("<svg></svg>");
        ok(&s);
        s.push_str("<style></style>");
        bad(&s, &["more than 200000 elements"]);

        let big = "a".repeat(MAX_INPUT);
        assert_eq!(ok(&big).nodes[1].text.len(), MAX_INPUT);
        bad(&format!("{big}a"), &["line 1", "16777217 bytes", "limit"]);
    }

    #[test]
    fn truncation_at_every_byte_never_panics() {
        let mut ok_prefixes = 0;
        for end in 0..=PAGE.len() {
            if !PAGE.is_char_boundary(end) {
                continue;
            }
            match parse(&PAGE[..end]) {
                Ok(t) => {
                    check_tree(&t);
                    ok_prefixes += 1;
                }
                Err(e) => assert!(e.starts_with("line "), "{e}"),
            }
        }
        assert!(ok_prefixes >= 2);
        // a truncated page is an error unless it cuts at a balanced point
        assert!(parse(&PAGE[..PAGE.len() - 2]).is_err());
        assert!(parse(PAGE).is_ok());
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

    #[test]
    fn mutation_fuzz_no_panic_no_hang() {
        const DICT: &[&str] = &[
            "<", ">", "</", "/>", "\"", "'", "&", ";", "=", "<!--", "-->", "<![CDATA[", "]]>", "<!DOCTYPE html>",
            "<svg>", "</svg>", "<svg/>", "<style>", "</style>", "<p>", "</p>", "<div>", "</div>", "<br>", "&amp;",
            "&#x", "&#", " ", "\n", "\r", "class=\"", "id=", "<script>", "é", "\u{0}", "<?", "</STYLE",
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let started = Instant::now();
        let mut accepted = 0;
        for iter in 0..6000 {
            let mut b = PAGE.as_bytes().to_vec();
            for _ in 0..1 + rng.below(4) {
                if b.is_empty() {
                    break;
                }
                let at = rng.below(b.len());
                match rng.below(4) {
                    0 => b[at] = b"<>\"'&;/=! \n#x-a"[rng.below(15)],
                    1 => {
                        let n = (1 + rng.below(8)).min(b.len() - at);
                        b.drain(at..at + n);
                    }
                    2 => {
                        let t = DICT[rng.below(DICT.len())];
                        b.splice(at..at, t.bytes());
                    }
                    _ => {
                        let n = (1 + rng.below(40)).min(b.len() - at);
                        let chunk = b[at..at + n].to_vec();
                        b.splice(at..at, chunk);
                    }
                }
            }
            let s = String::from_utf8_lossy(&b);
            let t0 = Instant::now();
            match parse(&s) {
                Ok(t) => {
                    check_tree(&t);
                    accepted += 1;
                }
                Err(e) => assert!(e.starts_with("line "), "{e}"),
            }
            assert!(t0.elapsed() < Duration::from_secs(2), "iteration {iter} took {:?}", t0.elapsed());
        }
        assert!(accepted > 0, "no mutation stayed valid; the fuzz is vacuous");
        assert!(started.elapsed() < Duration::from_secs(60), "fuzz took {:?}", started.elapsed());
    }

    #[test]
    fn pathological_inputs_are_linear() {
        // Each of these would be quadratic with a naive scan; a generous budget catches it.
        let cases: Vec<String> = vec![
            format!("<svg>{}", "<svg ".repeat(200_000)),
            format!("<svg>{}", "<!--".repeat(200_000)),
            format!("<style>{}", "</style ".repeat(200_000)),
            format!("<style>{}", "<".repeat(1_000_000)),
            format!("<p a=\"{}", "<a ".repeat(300_000)),
            "&".repeat(1_000_000),
            "<!--".repeat(1_000_000),
            format!("<svg>{}</svg>", "<svg/>".repeat(200_000)),
            format!("<svg>{}", "</svg ".repeat(200_000)),
            format!("<p {}", "a ".repeat(500_000)),
            "<br>".repeat(200_000) + &"<".repeat(500_000),
        ];
        for (i, c) in cases.iter().enumerate() {
            let t0 = Instant::now();
            let _ = parse(c);
            assert!(t0.elapsed() < Duration::from_secs(5), "case {i} took {:?}", t0.elapsed());
        }
    }
}
