//! A strict XML subset parser for SVG input (design section 2).
//!
//! Iterative (explicit stack), UTF-8 only, no DTD, five predefined entities and
//! numeric character references. Elements outside the SVG namespace, and the
//! `title`, `desc` and `metadata` subtrees, are skipped but still checked for
//! well-formedness.
//!
//! The returned tree is at most `max_depth` deep; dropping it recurses to that
//! depth, so callers should keep `max_depth` small (the SVG limit is 32).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Child>,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub(crate) enum Child {
    Element(Element),
    Text(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ns {
    None,
    Svg,
    Xlink,
    Xml,
    Other,
}

fn classify(uri: &str) -> Ns {
    match uri {
        SVG_NS => Ns::Svg,
        XLINK_NS => Ns::Xlink,
        XML_NS => Ns::Xml,
        "" => Ns::None,
        _ => Ns::Other,
    }
}

struct Frame<'a> {
    qname: &'a str,
    /// `None` for a skipped element (and everything below it).
    elem: Option<Element>,
    /// Namespace prefixes declared on this element, popped when it closes.
    declared: Vec<&'a str>,
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
    bom_len: usize,
    line: usize,
    counted: usize,
    stack: Vec<Frame<'a>>,
    root: Option<Element>,
    ns: HashMap<&'a str, Vec<Cow<'a, str>>>,
    count: usize,
    max_depth: usize,
    max_elements: usize,
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b':' || c >= 0x80
}

fn is_name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':') || c >= 0x80
}

/// Truncates a name for an error message.
fn short(s: &str) -> String {
    match s.char_indices().nth(40) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

fn split_qname(n: &str) -> Option<(Option<&str>, &str)> {
    match n.find(':') {
        None => Some((None, n)),
        Some(i) => {
            let (p, l) = (&n[..i], &n[i + 1..]);
            if p.is_empty() || l.is_empty() || l.contains(':') {
                None
            } else {
                Some((Some(p), l))
            }
        }
    }
}

fn xml_char_ok(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')
}

fn newlines(b: &[u8]) -> usize {
    b.iter().filter(|&&c| c == b'\n').count()
}

pub(crate) fn parse(data: &[u8], max_depth: usize, max_elements: usize) -> Result<Element, String> {
    if data.starts_with(&[0xFF, 0xFE])
        || data.starts_with(&[0xFE, 0xFF])
        || data.starts_with(b"<\0")
        || data.starts_with(b"\0<")
    {
        return Err("line 1: UTF-16 is not supported, the document must be UTF-8".to_string());
    }
    let s = std::str::from_utf8(data).map_err(|e| {
        let at = e.valid_up_to();
        format!(
            "line {}: invalid UTF-8 at byte {}",
            newlines(data.get(..at).unwrap_or(data)) + 1,
            at
        )
    })?;
    if let Some(i) = data.iter().position(|&c| c < 0x20 && !is_ws(c)) {
        return Err(format!(
            "line {}: control character 0x{:02X} is not allowed",
            newlines(data.get(..i).unwrap_or(data)) + 1,
            data.get(i).copied().unwrap_or(0)
        ));
    }
    let bom_len = if data.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    Parser {
        s,
        b: data,
        pos: bom_len,
        bom_len,
        line: 1,
        counted: 0,
        stack: Vec::new(),
        root: None,
        ns: HashMap::new(),
        count: 0,
        max_depth,
        max_elements,
    }
    .run()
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

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while self.b.get(self.pos).is_some_and(|&c| is_ws(c)) {
            self.pos += 1;
        }
        self.pos > start
    }

    fn name(&mut self) -> Result<&'a str, String> {
        let s: &'a str = self.s;
        let start = self.pos;
        match self.b.get(start) {
            Some(&c) if is_name_start(c) => {}
            _ => return Err(self.err(start, "expected a name")),
        }
        let mut p = start + 1;
        while self.b.get(p).is_some_and(|&c| is_name_byte(c)) {
            p += 1;
        }
        self.pos = p;
        Ok(&s[start..p])
    }

    fn lookup(&self, prefix: &str) -> Option<Ns> {
        if let Some(u) = self.ns.get(prefix).and_then(|v| v.last()) {
            return Some(classify(u));
        }
        match prefix {
            "xml" => Some(Ns::Xml),
            "xlink" => Some(Ns::Xlink),
            _ => None,
        }
    }

    fn declare(&mut self, frame: &mut Frame<'a>, prefix: &'a str, uri: Cow<'a, str>) {
        self.ns.entry(prefix).or_default().push(uri);
        frame.declared.push(prefix);
    }

    fn run(mut self) -> Result<Element, String> {
        let len = self.b.len();
        while self.pos < len {
            if self.b[self.pos] != b'<' {
                self.text()?;
                continue;
            }
            match self.b.get(self.pos + 1) {
                Some(b'/') => self.end_tag()?,
                Some(b'!') => self.bang()?,
                Some(b'?') => self.pi()?,
                Some(_) => self.start_tag()?,
                None => return Err(self.err(len, "unterminated tag")),
            }
        }
        if let Some(f) = self.stack.last() {
            return Err(self.err(len, format!("unclosed element <{}>", short(f.qname))));
        }
        match self.root.take() {
            Some(r) => Ok(r),
            None => Err(self.err(len, "no root element")),
        }
    }

    fn push_text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        if let Some(el) = self.stack.last_mut().and_then(|f| f.elem.as_mut()) {
            if let Some(Child::Text(prev)) = el.children.last_mut() {
                prev.push_str(t);
            } else {
                el.children.push(Child::Text(t.to_string()));
            }
        }
    }

    fn text(&mut self) -> Result<(), String> {
        let s: &'a str = self.s;
        let start = self.pos;
        let end = self.b[start..]
            .iter()
            .position(|&c| c == b'<')
            .map_or(self.b.len(), |i| start + i);
        let raw = &s[start..end];
        if self.stack.is_empty() {
            if let Some(i) = raw.bytes().position(|c| !is_ws(c)) {
                return Err(self.err(start + i, "text outside the root element"));
            }
        } else {
            if let Some(i) = raw.find("]]>") {
                return Err(self.err(start + i, "`]]>` is not allowed in text"));
            }
            let t = self.decode(raw, start, false)?;
            self.push_text(&t);
        }
        self.pos = end;
        Ok(())
    }

    /// Expands entities and normalises line ends (and, for attributes, tabs
    /// and newlines to spaces). `base` is the byte offset of `raw`.
    fn decode(&self, raw: &'a str, base: usize, attr: bool) -> Result<Cow<'a, str>, String> {
        let special = |c: u8| c == b'&' || c == b'\r' || (attr && (c == b'\t' || c == b'\n'));
        if !raw.bytes().any(special) {
            return Ok(Cow::Borrowed(raw));
        }
        let bytes = raw.as_bytes();
        let mut out = String::with_capacity(raw.len());
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'&' => {
                    let window_end = bytes.len().min(i + 1 + 16);
                    let k = bytes[i + 1..window_end].iter().position(|&c| c == b';');
                    let Some(k) = k else {
                        return Err(self.err(base + i, "`&` does not start a terminated entity reference"));
                    };
                    let body = &raw[i + 1..i + 1 + k];
                    out.push(self.entity(body, base + i)?);
                    i += k + 2;
                }
                b'\r' => {
                    out.push(if attr { ' ' } else { '\n' });
                    i += if bytes.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                }
                c if attr && (c == b'\t' || c == b'\n') => {
                    out.push(' ');
                    i += 1;
                }
                _ => {
                    let from = i;
                    while i < bytes.len() && !special(bytes[i]) {
                        i += 1;
                    }
                    out.push_str(&raw[from..i]);
                }
            }
        }
        Ok(Cow::Owned(out))
    }

    fn entity(&self, body: &str, at: usize) -> Result<char, String> {
        match body {
            "lt" => return Ok('<'),
            "gt" => return Ok('>'),
            "amp" => return Ok('&'),
            "quot" => return Ok('"'),
            "apos" => return Ok('\''),
            _ => {}
        }
        let Some(num) = body.strip_prefix('#') else {
            return Err(self.err(at, format!("unknown entity `&{};`", short(body))));
        };
        let (digits, radix) = match num.strip_prefix('x') {
            Some(h) => (h, 16),
            None => (num, 10),
        };
        let bad = || self.err(at, format!("invalid character reference `&{};`", short(body)));
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return Err(bad());
        }
        let v = u32::from_str_radix(digits, radix).map_err(|_| bad())?;
        match char::from_u32(v) {
            Some(c) if xml_char_ok(c) => Ok(c),
            _ => Err(bad()),
        }
    }

    fn end_tag(&mut self) -> Result<(), String> {
        let start = self.pos;
        self.pos += 2;
        let name = self.name()?;
        self.skip_ws();
        if self.b.get(self.pos) != Some(&b'>') {
            return Err(self.err(self.pos, format!("malformed closing tag </{}>", short(name))));
        }
        self.pos += 1;
        let Some(top) = self.stack.last() else {
            return Err(self.err(start, format!("unexpected closing tag </{}>", short(name))));
        };
        if top.qname != name {
            return Err(self.err(
                start,
                format!(
                    "mismatched closing tag </{}>, expected </{}>",
                    short(name),
                    short(top.qname)
                ),
            ));
        }
        self.close_top();
        Ok(())
    }

    fn close_top(&mut self) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        for p in frame.declared {
            if let Some(v) = self.ns.get_mut(p) {
                v.pop();
            }
        }
        if let Some(el) = frame.elem {
            if self.stack.is_empty() {
                self.root = Some(el);
            } else if let Some(parent) = self.stack.last_mut().and_then(|f| f.elem.as_mut()) {
                parent.children.push(Child::Element(el));
            }
        }
    }

    fn bang(&mut self) -> Result<(), String> {
        let s: &'a str = self.s;
        let start = self.pos;
        let rest = &self.b[start..];
        if rest.starts_with(b"<!--") {
            match s[start + 4..].find("-->") {
                Some(i) => self.pos = start + 4 + i + 3,
                None => return Err(self.err(self.b.len(), "unterminated comment")),
            }
        } else if rest.starts_with(b"<![CDATA[") {
            if self.stack.is_empty() {
                return Err(self.err(start, "CDATA section outside the root element"));
            }
            let from = start + 9;
            let Some(i) = s[from..].find("]]>") else {
                return Err(self.err(self.b.len(), "unterminated CDATA section"));
            };
            self.push_text(&s[from..from + i]);
            self.pos = from + i + 3;
        } else if rest.len() >= 9 && rest[2..9].eq_ignore_ascii_case(b"DOCTYPE") {
            return Err(self.err(start, "DOCTYPE is not allowed"));
        } else {
            return Err(self.err(start, "unsupported markup declaration"));
        }
        Ok(())
    }

    fn pi(&mut self) -> Result<(), String> {
        let s: &'a str = self.s;
        let start = self.pos;
        let from = start + 2;
        let Some(i) = s[from..].find("?>") else {
            return Err(self.err(self.b.len(), "unterminated processing instruction"));
        };
        let body = &s[from..from + i];
        let tlen = body
            .bytes()
            .position(|c| !is_name_byte(c))
            .unwrap_or(body.len());
        if !body.bytes().next().is_some_and(is_name_start) {
            return Err(self.err(start, "processing instruction without a target"));
        }
        let (target, rest) = body.split_at(tlen);
        if !rest.bytes().next().map_or(true, is_ws) {
            return Err(self.err(start, "malformed processing instruction"));
        }
        if target.eq_ignore_ascii_case("xml") {
            if target != "xml" || start != self.bom_len {
                return Err(self.err(start, "the XML declaration must be at the start of the document"));
            }
            decl(rest).map_err(|m| self.err(start, m))?;
        }
        self.pos = from + i + 2;
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn attributes(&mut self, qname: &str) -> Result<(Vec<(&'a str, Cow<'a, str>)>, bool), String> {
        let s: &'a str = self.s;
        let mut attrs: Vec<(&'a str, Cow<'a, str>)> = Vec::new();
        let mut set: HashSet<&'a str> = HashSet::new();
        loop {
            let had_ws = self.skip_ws();
            match self.b.get(self.pos) {
                None => {
                    return Err(self.err(self.b.len(), format!("unterminated start tag <{}>", short(qname))));
                }
                Some(b'>') => {
                    self.pos += 1;
                    return Ok((attrs, false));
                }
                Some(b'/') => {
                    if self.b.get(self.pos + 1) == Some(&b'>') {
                        self.pos += 2;
                        return Ok((attrs, true));
                    }
                    return Err(self.err(self.pos, format!("expected `/>` in <{}>", short(qname))));
                }
                Some(_) => {}
            }
            if !had_ws {
                return Err(self.err(self.pos, format!("missing whitespace before an attribute of <{}>", short(qname))));
            }
            let apos = self.pos;
            let aname = self.name()?;
            self.skip_ws();
            if self.b.get(self.pos) != Some(&b'=') {
                return Err(self.err(self.pos, format!("attribute `{}` of <{}> has no value", short(aname), short(qname))));
            }
            self.pos += 1;
            self.skip_ws();
            let quote = match self.b.get(self.pos) {
                Some(&q) if q == b'"' || q == b'\'' => q,
                _ => {
                    return Err(self.err(self.pos, format!("value of attribute `{}` of <{}> is not quoted", short(aname), short(qname))));
                }
            };
            let vstart = self.pos + 1;
            let found = self.b[vstart..].iter().position(|&c| c == quote || c == b'<');
            let vend = match found {
                None => return Err(self.err(self.b.len(), format!("unterminated value of attribute `{}`", short(aname)))),
                Some(i) => vstart + i,
            };
            if self.b[vend] == b'<' {
                return Err(self.err(vend, format!("`<` in the value of attribute `{}`", short(aname))));
            }
            let value = self.decode(&s[vstart..vend], vstart, true)?;
            self.pos = vend + 1;
            let dup = if attrs.len() >= 16 {
                if set.is_empty() {
                    set.extend(attrs.iter().map(|a| a.0));
                }
                !set.insert(aname)
            } else {
                attrs.iter().any(|a| a.0 == aname)
            };
            if dup {
                return Err(self.err(apos, format!("duplicate attribute `{}` on <{}>", short(aname), short(qname))));
            }
            attrs.push((aname, value));
        }
    }

    /// Declares namespaces, resolves the element and returns it unless it is
    /// to be skipped.
    fn build(
        &mut self,
        frame: &mut Frame<'a>,
        start: usize,
        raw_attrs: Vec<(&'a str, Cow<'a, str>)>,
        line: u32,
    ) -> Result<Option<Element>, String> {
        let qname = frame.qname;
        let is_root = self.stack.is_empty();
        let mut plain = Vec::new();
        let mut prefixed = Vec::new();
        for (n, v) in raw_attrs {
            if n == "xmlns" {
                if is_root && v != SVG_NS {
                    return Err(self.err(start, format!("xmlns on <{}> must be {SVG_NS}", short(qname))));
                }
                self.declare(frame, "", v);
            } else if let Some(p) = n.strip_prefix("xmlns:") {
                if p.is_empty() || p.contains(':') || p == "xml" || p == "xmlns" || v.is_empty() {
                    return Err(self.err(start, format!("invalid namespace declaration `{}` on <{}>", short(n), short(qname))));
                }
                self.declare(frame, p, v);
            } else if n.contains(':') {
                prefixed.push((n, v));
            } else {
                plain.push((n, v));
            }
        }
        let unbound = |p: &str| self.err(start, format!("unbound namespace prefix `{}` on <{}>", short(p), short(qname)));
        let Some((eprefix, local)) = split_qname(qname) else {
            return Err(self.err(start, format!("invalid element name `{}`", short(qname))));
        };
        let svg = match eprefix {
            None => matches!(self.lookup(""), None | Some(Ns::None) | Some(Ns::Svg)),
            Some(p) => match self.lookup(p) {
                Some(n) => n == Ns::Svg,
                None => return Err(unbound(p)),
            },
        };
        if is_root && !(svg && local == "svg") {
            return Err(self.err(
                start,
                format!("root element is <{}>, expected <svg> in the SVG namespace", short(qname)),
            ));
        }
        if !svg || matches!(local, "title" | "desc" | "metadata") {
            return Ok(None);
        }
        let mut attrs: Vec<(String, String)> = plain
            .into_iter()
            .map(|(n, v)| (n.to_owned(), v.into_owned()))
            .collect();
        for (n, v) in prefixed {
            let Some((Some(p), l)) = split_qname(n) else {
                return Err(self.err(start, format!("invalid attribute name `{}` on <{}>", short(n), short(qname))));
            };
            let Some(ns) = self.lookup(p) else {
                return Err(unbound(p));
            };
            let mapped = match (ns, l) {
                (Ns::Xlink, "href") => "href",
                (Ns::Xml, "space") => "xml:space",
                _ => continue,
            };
            if attrs.iter().any(|a| a.0 == mapped) {
                return Err(self.err(start, format!("duplicate attribute `{mapped}` on <{}>", short(qname))));
            }
            attrs.push((mapped.to_owned(), v.into_owned()));
        }
        Ok(Some(Element {
            name: local.to_owned(),
            attrs,
            children: Vec::new(),
            line,
        }))
    }

    fn start_tag(&mut self) -> Result<(), String> {
        let start = self.pos;
        if self.stack.is_empty() && self.root.is_some() {
            return Err(self.err(start, "second root element"));
        }
        self.pos += 1;
        let qname = self.name()?;
        self.count += 1;
        if self.count > self.max_elements {
            return Err(self.err(start, format!("more than {} elements", self.max_elements)));
        }
        if self.stack.len() >= self.max_depth {
            return Err(self.err(
                start,
                format!("<{}> is nested deeper than {} levels", short(qname), self.max_depth),
            ));
        }
        let line = self.line_at(start);
        let (raw_attrs, empty) = self.attributes(qname)?;
        let mut frame = Frame {
            qname,
            elem: None,
            declared: Vec::new(),
        };
        if self.stack.last().map_or(true, |f| f.elem.is_some()) {
            frame.elem = self.build(&mut frame, start, raw_attrs, line)?;
        }
        self.stack.push(frame);
        if empty {
            self.close_top();
        }
        Ok(())
    }
}

/// Validates the pseudo-attributes of an XML declaration.
fn decl(rest: &str) -> Result<(), String> {
    let b = rest.as_bytes();
    let mut i = 0;
    loop {
        while i < b.len() && is_ws(b[i]) {
            i += 1;
        }
        if i >= b.len() {
            return Ok(());
        }
        let ns = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        let key = &rest[ns..i];
        let bad = || "malformed XML declaration".to_string();
        if key.is_empty() {
            return Err(bad());
        }
        while i < b.len() && is_ws(b[i]) {
            i += 1;
        }
        if b.get(i) != Some(&b'=') {
            return Err(bad());
        }
        i += 1;
        while i < b.len() && is_ws(b[i]) {
            i += 1;
        }
        let q = match b.get(i) {
            Some(&q) if q == b'"' || q == b'\'' => q,
            _ => return Err(bad()),
        };
        i += 1;
        let vs = i;
        while i < b.len() && b[i] != q {
            i += 1;
        }
        if i >= b.len() {
            return Err(bad());
        }
        let val = &rest[vs..i];
        i += 1;
        if key == "encoding" && !val.eq_ignore_ascii_case("utf-8") {
            return Err(format!("unsupported encoding `{}`, only UTF-8 is accepted", short(val)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn p(s: &str) -> Result<Element, String> {
        parse(s.as_bytes(), 32, 100_000)
    }
    fn ok(s: &str) -> Element {
        p(s).unwrap_or_else(|e| panic!("{e}\n{s}"))
    }
    fn bad(s: &str, want: &str) {
        match p(s) {
            Ok(_) => panic!("accepted: {s}"),
            Err(e) => assert!(e.contains(want), "error `{e}` lacks `{want}` for {s}"),
        }
    }
    fn elems(e: &Element) -> Vec<&Element> {
        e.children
            .iter()
            .filter_map(|c| if let Child::Element(x) = c { Some(x) } else { None })
            .collect()
    }
    fn attr<'a>(e: &'a Element, n: &str) -> Option<&'a str> {
        e.attrs.iter().find(|a| a.0 == n).map(|a| a.1.as_str())
    }
    fn texts(e: &Element) -> Vec<&str> {
        e.children
            .iter()
            .filter_map(|c| if let Child::Text(x) = c { Some(x.as_str()) } else { None })
            .collect()
    }

    #[test]
    fn well_formed() {
        let r = ok("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- c -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" width='10' height=\"20\">\n  <g id=\"a\"><rect x=\"1\"/></g>\n  <text>hi</text>\n</svg>\n<!-- end -->\n");
        assert_eq!(r.name, "svg");
        assert_eq!(attr(&r, "width"), Some("10"));
        assert_eq!(attr(&r, "xmlns"), None);
        let k = elems(&r);
        assert_eq!(k.len(), 2);
        assert_eq!(k[0].name, "g");
        assert_eq!(elems(k[0])[0].name, "rect");
        assert_eq!(texts(k[1]), ["hi"]);
        assert_eq!(r.line, 3);
        assert_eq!(k[0].line, 4);
        assert_eq!(k[1].line, 5);
    }

    #[test]
    fn bom_and_encodings() {
        let mut d = vec![0xEF, 0xBB, 0xBF];
        d.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"utf-8\"?><svg/>");
        assert!(parse(&d, 32, 10).is_ok());
        bad("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><svg/>", "unsupported encoding");
        bad("<?xml version=\"1.0\" encoding=\"UTF-16\"?><svg/>", "UTF-16");
        bad(" <?xml version=\"1.0\"?><svg/>", "start of the document");
        bad("<svg/><?xml version=\"1.0\"?>", "start of the document");
        bad("<?xml version=1.0?><svg/>", "malformed XML declaration");
        let e = parse(&[0xFF, 0xFE, b'<', 0, b's', 0], 32, 10).unwrap_err();
        assert!(e.contains("UTF-16"));
        assert!(parse(&[0xFE, 0xFF, 0, b'<'], 32, 10).unwrap_err().contains("UTF-16"));
        assert!(parse(b"<\0s\0v\0g\0/\0>\0", 32, 10).unwrap_err().contains("UTF-16"));
        assert!(parse(b"\0<\0s", 32, 10).unwrap_err().contains("UTF-16"));
    }

    #[test]
    fn doctype_rejected() {
        bad("<!DOCTYPE svg><svg/>", "line 1: DOCTYPE");
        bad("<?xml version=\"1.0\"?>\n<!doctype svg>\n<svg/>", "line 2: DOCTYPE");
        bad("<svg><!DOCTYPE x></svg>", "DOCTYPE");
        bad("<svg/><!DOCTYPE x>", "DOCTYPE");
        let laughs = "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n <!ENTITY lol \"lol\">\n <!ENTITY lol2 \"&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;\">\n]>\n<svg><text>&lol2;</text></svg>";
        bad(laughs, "line 2: DOCTYPE");
        bad("<!DOCTYPE svg SYSTEM \"http://evil/x.dtd\"><svg/>", "DOCTYPE");
        bad("<!DOCTYPE svg [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><svg>&xxe;</svg>", "DOCTYPE");
        bad("<svg>&xxe;</svg>", "unknown entity `&xxe;`");
        bad("<svg><!ENTITY a \"b\"></svg>", "unsupported markup declaration");
        bad("<!DOCTY", "unsupported markup declaration");
        // inside a comment it is only text
        ok("<!-- <!DOCTYPE x [<!ENTITY a 'b'>]> --><svg/>");
        ok("<svg><!-- <!DOCTYPE x> --></svg>");
    }

    #[test]
    fn entities() {
        let r = ok("<svg a=\"&lt;&gt;&amp;&quot;&apos;\">&lt;&#65;&#x41;&#x1F600;&gt;</svg>");
        assert_eq!(attr(&r, "a"), Some("<>&\"'"));
        assert_eq!(texts(&r), ["<AA\u{1F600}>"]);
        for e in [
            "&#0;", "&#xD800;", "&#xDFFF;", "&#x110000;", "&#99999999999999;", "&#;", "&#x;", "&#X41;",
            "&#-1;", "&#+65;", "&#1;", "&#xFFFE;", "&#xFFFF;", "&foo;", "&nbsp;", "&", "&amp", "&lt &gt;",
            "&#x0000000000000041;", "&&amp;", "&#65 ;",
        ] {
            assert!(p(&format!("<svg a=\"{e}\"/>")).is_err(), "attr {e}");
            assert!(p(&format!("<svg>{e}</svg>")).is_err(), "text {e}");
        }
        bad("<svg a=\"&bogus;\"/>", "line 1: unknown entity");
        bad("<svg>\n\n&bogus;</svg>", "line 3: unknown entity");
        bad("&amp;<svg/>", "text outside");
    }

    #[test]
    fn cdata_text_and_merge() {
        let r = ok("<svg>a<![CDATA[<b> & ]]>c&amp;<!-- x -->d<?pi x?>e</svg>");
        assert_eq!(texts(&r), ["a<b> & c&de"]);
        bad("<![CDATA[x]]><svg/>", "outside");
        bad("<svg><![CDATA[x</svg>", "unterminated CDATA");
        bad("<svg>a]]>b</svg>", "`]]>`");
        let r = ok("<svg>\n  <g/>\n</svg>");
        assert_eq!(r.children.len(), 3);
        assert_eq!(texts(&r), ["\n  ", "\n"]);
        let r = ok("<svg>a\r\nb\rc</svg>");
        assert_eq!(texts(&r), ["a\nb\nc"]);
    }

    #[test]
    fn comments_and_pis() {
        ok("<svg><!--a--><?x y?><?x?></svg>");
        bad("<svg><!-- never closed </svg>", "unterminated comment");
        bad("<svg><?pi never closed</svg>", "unterminated processing");
        bad("<svg><? x ?></svg>", "without a target");
        bad("<svg><?x-y?z?></svg>", "");
    }

    #[test]
    fn namespaces() {
        ok("<svg/>");
        ok("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"/>");
        bad("<svg xmlns=\"http://example.com/\"/>", "xmlns on <svg> must be");
        bad("<svg xmlns=\"\"/>", "xmlns on <svg> must be");
        bad("<html xmlns=\"http://www.w3.org/2000/svg\"/>", "root element is <html>");
        bad("<x:svg xmlns:x=\"http://example.com/\"/>", "root element is <x:svg>");
        bad("<x:svg/>", "unbound namespace prefix `x`");
        let r = ok("<s:svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:g/></s:svg>");
        assert_eq!(r.name, "svg");
        assert_eq!(elems(&r)[0].name, "g");
        bad("<svg xmlns:xml=\"x\"/>", "invalid namespace declaration");
        bad("<svg xmlns:xmlns=\"x\"/>", "invalid namespace declaration");
        bad("<svg xmlns:a=\"\"/>", "invalid namespace declaration");
        bad("<svg xmlns:=\"x\"/>", "invalid namespace declaration");
    }

    #[test]
    fn prefixed_attributes() {
        let r = ok("<svg xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:ink=\"http://i/\" xml:space=\"preserve\" ink:label=\"x\" xlink:title=\"t\"><use xlink:href=\"#a\" xml:lang=\"en\" fill=\"red\"/></svg>");
        assert_eq!(attr(&r, "xml:space"), Some("preserve"));
        assert_eq!(r.attrs.len(), 1);
        let u = elems(&r)[0];
        assert_eq!(attr(u, "href"), Some("#a"));
        assert_eq!(attr(u, "fill"), Some("red"));
        assert_eq!(u.attrs.len(), 2);
        // xlink without a declaration is still xlink
        assert_eq!(attr(elems(&ok("<svg><use xlink:href=\"#b\"/></svg>"))[0], "href"), Some("#b"));
        bad("<svg><g foo:bar=\"1\"/></svg>", "unbound namespace prefix `foo`");
        bad("<svg><use href=\"#a\" xlink:href=\"#b\"/></svg>", "duplicate attribute `href`");
        bad("<svg xmlns:x=\"http://www.w3.org/1999/xlink\"><use x:href=\"#a\" xlink:href=\"#b\"/></svg>", "duplicate attribute `href`");
        bad("<svg><g a:b:c=\"1\"/></svg>", "invalid attribute name");
        // a prefix rebound to something else is not xlink
        let r = ok("<svg xmlns:xlink=\"http://x/\"><use xlink:href=\"#a\"/></svg>");
        assert_eq!(attr(elems(&r)[0], "href"), None);
    }

    #[test]
    fn foreign_and_metadata_skipped() {
        let doc = "<svg xmlns:sodipodi=\"http://s/\" xmlns:inkscape=\"http://i/\">\n<sodipodi:namedview id=\"v\"><g><rect/></g></sodipodi:namedview>\n<title>T <b>x</b> &amp;</title><desc>d</desc><metadata><rdf:RDF xmlns:rdf=\"http://r/\"><cc:Work xmlns:cc=\"http://c/\"/></rdf:RDF></metadata>\n<rect id=\"r\"/></svg>";
        let r = ok(doc);
        let k = elems(&r);
        assert_eq!(k.len(), 1);
        assert_eq!(k[0].name, "rect");
        assert_eq!(k[0].line, 4);
        assert!(texts(&r).iter().all(|t| t.trim().is_empty()));
        // child switching the default namespace is skipped with its subtree
        let r = ok("<svg><foo xmlns=\"http://other/\"><g/></foo><g/></svg>");
        assert_eq!(elems(&r).len(), 1);
        // and the scope ends with the element
        let r = ok("<svg><foo xmlns=\"http://other/\"/><g/></svg>");
        assert_eq!(elems(&r)[0].name, "g");
        // skipped subtrees are still checked
        bad("<svg><title><b></title></svg>", "mismatched closing tag </title>, expected </b>");
        bad("<svg><sodipodi:x xmlns:sodipodi=\"u\" a=\"1\" a=\"2\"/></svg>", "duplicate attribute");
        bad("<svg><title>&bogus;</title></svg>", "unknown entity");
        bad("<svg><metadata><a b=c/></metadata></svg>", "not quoted");
        bad("<svg><title>x</svg>", "mismatched");
        // namespaced svg elements via prefix are kept
        let r = ok("<svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:rect/></svg>");
        assert_eq!(elems(&r)[0].name, "rect");
    }

    #[test]
    fn malformed() {
        bad("<svg a=\"1\" a=\"2\"/>", "line 1: duplicate attribute `a` on <svg>");
        bad("<svg>\n<g\n a=\"1\"\n a='2'/></svg>", "line 4: duplicate attribute");
        bad("<svg a=1/>", "not quoted");
        bad("<svg a/>", "has no value");
        bad("<svg a=\"1/>", "unterminated value of attribute `a`");
        bad("<svg a=\"x<y\"/>", "`<` in the value of attribute `a`");
        bad("<svg a=\"1\"b=\"2\"/>", "missing whitespace");
        bad("<svg><g></svg>", "mismatched closing tag </svg>, expected </g>");
        bad("<svg><g></g>", "unclosed element <svg>");
        bad("<svg>", "unclosed element <svg>");
        bad("<svg></svg></svg>", "unexpected closing tag");
        bad("</svg>", "unexpected closing tag");
        bad("hi<svg/>", "text outside the root element");
        bad("<svg/>hi", "text outside the root element");
        bad("<svg/>\n\n<svg/>", "line 3: second root element");
        bad("<svg/><g/>", "second root element");
        bad("", "no root element");
        bad("  \n ", "no root element");
        bad("<!-- c -->", "no root element");
        bad("<", "unterminated tag");
        bad("<svg", "unterminated start tag");
        bad("<svg/", "expected `/>`");
        bad("<svg /x>", "expected `/>`");
        bad("<svg></svg x>", "malformed closing tag");
        bad("<1svg/>", "expected a name");
        bad("< svg/>", "expected a name");
        bad("<svg><:a/></svg>", "invalid element name");
        bad("<svg><a:/></svg>", "invalid element name");
        bad("<svg a=\"1\" =\"2\"/>", "expected a name");
        ok("<svg\n a = \"1\"\n b = '2' ></svg\n>");
    }

    #[test]
    fn attribute_normalisation() {
        let r = ok("<svg a=\"x\ty\nz\r\nw\rv\" b=\"&#10;&#9;&#13;\" c=\"it's\" d='say \"hi\"'/>");
        assert_eq!(attr(&r, "a"), Some("x y z w v"));
        assert_eq!(attr(&r, "b"), Some("\n\t\r"));
        assert_eq!(attr(&r, "c"), Some("it's"));
        assert_eq!(attr(&r, "d"), Some("say \"hi\""));
    }

    #[test]
    fn unicode_names_and_values() {
        let r = ok("<svg data-é=\"ü€\"><gé/></svg>");
        assert_eq!(attr(&r, "data-é"), Some("ü€"));
        assert_eq!(elems(&r)[0].name, "gé");
    }

    #[test]
    fn depth_limit() {
        let nest = |n: usize| format!("<svg>{}{}</svg>", "<g>".repeat(n - 1), "</g>".repeat(n - 1));
        assert!(parse(nest(32).as_bytes(), 32, 1000).is_ok());
        let e = parse(nest(33).as_bytes(), 32, 1000).unwrap_err();
        assert!(e.contains("deeper than 32"), "{e}");
        assert!(parse(b"<svg/>", 0, 10).is_err());
        assert!(parse(b"<svg/>", 1, 10).is_ok());
        // skipped and empty elements count too
        let d = format!("<svg>{}</svg>", "<x:a xmlns:x=\"u\">".repeat(3));
        assert!(parse(d.as_bytes(), 3, 10).is_err());
        let d = "<svg><g/></svg>";
        assert!(parse(d.as_bytes(), 2, 10).is_ok());
        assert!(parse(d.as_bytes(), 1, 10).is_err());
    }

    #[test]
    fn deep_nesting_rejected_fast() {
        let n = 100_000;
        let doc = format!("<svg>{}{}</svg>", "<g>".repeat(n), "</g>".repeat(n));
        let t = Instant::now();
        let e = parse(doc.as_bytes(), 32, 1_000_000).unwrap_err();
        assert!(e.contains("deeper than 32"), "{e}");
        assert!(t.elapsed().as_secs_f64() < 1.0);
        // skipped elements nest the same way
        let doc = format!("<svg>{}</svg>", "<title>".repeat(n));
        assert!(parse(doc.as_bytes(), 32, 1_000_000).is_err());
        // a deep unclosed mismatch is an error, not a stack overflow
        let doc = "<g>".repeat(n);
        assert!(parse(doc.as_bytes(), 32, 1_000_000).is_err());
    }

    #[test]
    fn element_limit() {
        let doc = |n: usize| format!("<svg>{}</svg>", "<g/>".repeat(n - 1));
        assert!(parse(doc(10).as_bytes(), 32, 10).is_ok());
        let e = parse(doc(11).as_bytes(), 32, 10).unwrap_err();
        assert!(e.contains("more than 10 elements"), "{e}");
        // skipped elements and their children count
        let d = "<svg><title><a/><b/></title></svg>";
        assert!(parse(d.as_bytes(), 32, 5).is_ok());
        assert!(parse(d.as_bytes(), 32, 3).is_err());
        let d = "<svg><x:a xmlns:x=\"u\"><x:b/></x:a></svg>";
        assert!(parse(d.as_bytes(), 32, 3).is_ok());
        assert!(parse(d.as_bytes(), 32, 2).is_err());
        let big = format!("<svg>{}</svg>", "<g/>".repeat(1_000_000));
        let t = Instant::now();
        assert!(parse(big.as_bytes(), 32, 100_000).is_err());
        assert!(t.elapsed().as_secs_f64() < 2.0);
    }

    #[test]
    fn big_attribute() {
        let v = "a".repeat(1 << 20);
        let r = ok(&format!("<svg d=\"{v}\"/>"));
        assert_eq!(attr(&r, "d").map(str::len), Some(1 << 20));
        let v = "M 1 2 &amp;\n".repeat(100_000);
        let t = Instant::now();
        let r = ok(&format!("<svg d=\"{v}\"/>"));
        assert!(attr(&r, "d").is_some_and(|s| s.starts_with("M 1 2 & M")));
        assert!(t.elapsed().as_secs_f64() < 1.0);
        // unterminated 1 MB value
        assert!(p(&format!("<svg d=\"{}", "a".repeat(1 << 20))).is_err());
        // 1 MB name in a message stays short
        let e = p(&format!("<svg><{}></svg>", "n".repeat(1 << 20))).unwrap_err();
        assert!(e.len() < 300, "{}", e.len());
    }

    #[test]
    fn many_attributes_and_namespaces() {
        let attrs: String = (0..20_000).map(|i| format!(" a{i}=\"{i}\"")).collect();
        let t = Instant::now();
        let r = ok(&format!("<svg{attrs}/>"));
        assert_eq!(r.attrs.len(), 20_000);
        assert!(p(&format!("<svg{attrs} a19999=\"x\"/>")).is_err());
        assert!(p(&format!("<svg{attrs} a0=\"x\"/>")).is_err());
        // many declarations, many lookups
        let decls: String = (0..20_000).map(|i| format!(" xmlns:p{i}=\"u{i}\"")).collect();
        let kids = "<g/>".repeat(20_000);
        let r = ok(&format!("<svg{decls}>{kids}</svg>"));
        assert_eq!(elems(&r).len(), 20_000);
        assert!(t.elapsed().as_secs_f64() < 3.0);
    }

    #[test]
    fn invalid_utf8() {
        let e = parse(b"<svg>\n<g a=\"\xFF\"/></svg>", 32, 10).unwrap_err();
        assert!(e.starts_with("line 2: invalid UTF-8"), "{e}");
        assert!(parse(b"<svg>\xC3</svg>", 32, 10).is_err());
        assert!(parse(b"<svg>\xED\xA0\x80</svg>", 32, 10).is_err());
        assert!(parse(b"<svg>\xC0\xAF</svg>", 32, 10).is_err());
        assert!(parse(&[0x80], 32, 10).is_err());
    }

    #[test]
    fn control_characters() {
        let e = parse(b"<svg>\n\x01</svg>", 32, 10).unwrap_err();
        assert!(e.starts_with("line 2: control character 0x01"), "{e}");
        assert!(parse(b"<svg a=\"\x00\"/>", 32, 10).is_err());
        assert!(parse(b"<svg><!-- \x08 --></svg>", 32, 10).is_err());
        assert!(parse(b"<svg>\t\r\n</svg>", 32, 10).is_ok());
    }

    #[test]
    fn line_numbers() {
        let r = ok("<svg>\r\n<g/>\r\n\r\n<rect/>\n<!-- a\nb\nc -->\n<path\n d=\"M\n0 0\"/></svg>");
        let g = elems(&r)[0];
        assert_eq!(g.line, 2);
        let k = elems(&r);
        assert_eq!(k[1].line, 4);
        assert_eq!(k[2].line, 8);
        bad("<svg>\n<g>\n</svg>", "line 3: mismatched");
        bad("<svg>\n<g>\n", "line 3: unclosed");
        bad("<svg>\n\n<g a=\"1\"\n\n b=2/></svg>", "line 5: value of attribute `b`");
    }

    #[test]
    fn truncated_at_every_byte() {
        let doc = "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- é -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width='1&#65;'>\n<title>t</title><sodipodi:x xmlns:sodipodi=\"u\"/><g id=\"a\" xlink:href=\"#q\"><![CDATA[x]]>&amp;é</g><?pi?></svg>";
        let b = doc.as_bytes();
        let end = doc.find("</svg>").unwrap() + "</svg>".len();
        assert!(parse(b, 32, 100).is_ok());
        for n in 0..b.len() {
            let r = parse(&b[..n], 32, 100);
            if n < end {
                assert!(r.is_err(), "prefix {n} accepted");
            }
        }
        // and with every byte flipped to something hostile
        for i in 0..b.len() {
            for x in [b'<', b'>', b'&', b'"', 0u8, 0xFF, b'/'] {
                let mut m = b.to_vec();
                m[i] = x;
                let _ = parse(&m, 32, 100);
            }
        }
    }
}
