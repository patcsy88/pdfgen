//! Arlington PDF Model checker (ISO 32000-2, PDF 2.0) for the PDFs this crate writes.
//!
//! Loads the vendored TSV models in `tests/arlington`, walks every object reachable
//! from the trailer and checks each key against its model row: type, version,
//! deprecation, required, direct/indirect, possible values, special-case predicates
//! and keys the model does not define. A predicate the checker cannot evaluate, or a
//! link to a model that is not vendored, is reported as an error, never skipped.
#![allow(dead_code)]

pub mod content;

use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// The value a `null` array element is checked as.
static NULL: Object = Object::Null;

const PDF_VERSION: f64 = 2.0;
const STD14: [&str; 14] = [
    "Times-Roman", "Times-Bold", "Times-Italic", "Times-BoldItalic", "Helvetica", "Helvetica-Bold",
    "Helvetica-Oblique", "Helvetica-BoldOblique", "Courier", "Courier-Bold", "Courier-Oblique",
    "Courier-BoldOblique", "Symbol", "ZapfDingbats",
];

#[derive(Clone)]
struct Row {
    key: String,
    types: String,
    since: String,
    deprecated: String,
    required: String,
    indirect: String,
    inheritable: bool,
    default: String,
    possible: String,
    special: String,
    link: String,
}

struct Model {
    name: String,
    rows: Vec<Row>,
}

impl Model {
    /// Rows `0*`, `1*`, ... of an array model are one repeating group: index `i` follows row `(i % n)*`.
    fn group_len(&self) -> usize {
        self.rows.iter().filter(|r| r.key.strip_suffix('*').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))).count()
    }

    fn row(&self, key: &str) -> Option<&Row> {
        let group = match (key.parse::<usize>(), self.group_len()) {
            (Ok(i), n) if n > 0 => self.rows.iter().find(|r| r.key == format!("{}*", i % n)),
            _ => None,
        };
        group.or_else(|| self.rows.iter().find(|r| r.key == key)).or_else(|| self.rows.iter().find(|r| r.key == "*"))
    }
}

fn load_models() -> HashMap<String, Model> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/arlington");
    let mut out = HashMap::new();
    for e in std::fs::read_dir(&dir).expect("vendored Arlington TSV directory") {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "tsv") {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&p).unwrap();
            let rows = text
                .lines()
                .skip(1)
                .map(|l| {
                    let c: Vec<&str> = l.split('\t').collect();
                    let g = |i: usize| c.get(i).copied().unwrap_or("").to_string();
                    Row {
                        key: g(0),
                        types: g(1),
                        since: g(2),
                        deprecated: g(3),
                        required: g(4),
                        indirect: g(5),
                        inheritable: g(6) == "TRUE",
                        default: g(7),
                        possible: g(8),
                        special: g(9),
                        link: g(10),
                    }
                })
                .collect();
            out.insert(name.clone(), Model { name, rows });
        }
    }
    // Arlington models a widget annotation and a form field apart, but a field with one widget is one dictionary
    // holding the keys of both (ISO 32000-2 12.7.4.1). `AnnotWidget+FieldTx` and the like are the two models in one:
    // the field's row wins for a key both define (`Ff`, `Parent`, `Kids`, `T`, `TU`).
    if let Some(widget) = out.get("AnnotWidget").map(|m| m.rows.clone()) {
        for f in MERGED_FIELDS {
            let Some(field) = out.get(f) else { continue };
            let mut rows = field.rows.clone();
            rows.extend(widget.iter().filter(|w| !field.rows.iter().any(|r| r.key == w.key)).cloned());
            let name = format!("AnnotWidget+{f}");
            out.insert(name.clone(), Model { name, rows });
        }
    }
    out
}

/// The field models that merge with `AnnotWidget`, in a fixed order (ties between equally fitting models go to the
/// first).
const MERGED_FIELDS: [&str; 7] = ["Field", "FieldTx", "FieldBtnPush", "FieldBtnCheckbox", "FieldBtnRadio", "FieldChoice", "FieldSig"];

/// Splits on `sep` outside (), [].
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), 0, 0i32);
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn strip_brackets(s: &str) -> &str {
    s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s)
}

/// The cell content for type index `i` of `n` types (`[a];[b]` form or shared).
fn cell(s: &str, i: usize, n: usize) -> &str {
    if s.is_empty() {
        return s;
    }
    if n > 1 && s.starts_with('[') {
        return split_top(s, ';').get(i).map(|x| strip_brackets(x)).unwrap_or("");
    }
    strip_brackets(s)
}

/// Unwraps version predicates around a type, value or link name; `None` when the
/// item does not apply to PDF 2.0 without extensions.
fn unwrap_ver(item: &str) -> Option<&str> {
    let item = item.trim();
    let Some(rest) = item.strip_prefix("fn:") else { return Some(item) };
    let (name, args) = rest.split_once('(')?;
    let args = split_top(args.strip_suffix(')')?, ',');
    let v: f64 = args.first()?.trim().parse().ok().unwrap_or(f64::NAN);
    match (name, args.len()) {
        ("SinceVersion", 2) if v <= PDF_VERSION => unwrap_ver(args[1]),
        ("IsPDFVersion", 2) if v == PDF_VERSION => unwrap_ver(args[1]),
        ("BeforeVersion", 2) if PDF_VERSION < v => unwrap_ver(args[1]),
        ("Deprecated", 2) if PDF_VERSION < v => unwrap_ver(args[1]),
        _ => None,
    }
}

/// "SinceVersion" column: `None` when the row exists only under an extension.
fn since_version(s: &str) -> Option<f64> {
    if let Ok(v) = s.parse() {
        return Some(v);
    }
    let inner = s.strip_prefix("fn:Eval(")?.strip_suffix(')')?;
    inner.split(" || ").find_map(|p| p.trim().parse().ok())
}

#[derive(Debug)]
enum E {
    Fn(String, Vec<E>),
    Atom(String),
    Bin(String, Box<E>, Box<E>),
}

fn tokenize(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if b[i] == b' ' {
            i += 1;
            continue;
        }
        if let Some(t @ ("&&" | "||" | "==" | "!=" | "<=" | ">=")) = s.get(i..i + 2) {
            out.push(t);
            i += 2;
            continue;
        }
        // A spaced " - " is subtraction; otherwise '-' belongs to a number.
        let minus = b[i] == b'-' && i > 0 && b[i - 1] == b' ' && b.get(i + 1) == Some(&b' ');
        // A `*` right after `::` is a wildcard path segment (`AP::N::*`), not multiplication.
        let wildcard = b[i] == b'*' && s[..i].ends_with("::");
        if !wildcard && (minus || b"(),<>+*".contains(&b[i])) {
            out.push(&s[i..i + 1]);
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && (!b" (),<>=!&|+*".contains(&b[i]) || (b[i] == b'*' && s[..i].ends_with("::"))) {
            i += 1;
        }
        if i == st {
            i += 1; // stray operator character: kept so the parser rejects it
        }
        out.push(&s[st..i]);
    }
    out
}

struct Parser<'t> {
    t: Vec<&'t str>,
    i: usize,
}

impl<'t> Parser<'t> {
    fn peek(&self) -> Option<&'t str> {
        self.t.get(self.i).copied()
    }
    fn bump(&mut self) -> Option<&'t str> {
        self.i += 1;
        self.t.get(self.i - 1).copied()
    }
    fn binary(&mut self, ops: &[&str], next: fn(&mut Self) -> Result<E, String>) -> Result<E, String> {
        let mut l = next(self)?;
        while let Some(op) = self.peek().filter(|p| ops.contains(p)) {
            self.i += 1;
            l = E::Bin(op.to_string(), Box::new(l), Box::new(next(self)?));
        }
        Ok(l)
    }
    fn or(&mut self) -> Result<E, String> {
        self.binary(&["||"], Self::and)
    }
    fn and(&mut self) -> Result<E, String> {
        self.binary(&["&&"], Self::cmp)
    }
    fn cmp(&mut self) -> Result<E, String> {
        self.binary(&["==", "!=", "<", "<=", ">", ">="], Self::add)
    }
    fn add(&mut self) -> Result<E, String> {
        self.binary(&["+", "-"], Self::mul)
    }
    fn mul(&mut self) -> Result<E, String> {
        self.binary(&["*", "mod"], Self::prim)
    }
    fn prim(&mut self) -> Result<E, String> {
        match self.bump() {
            Some("(") => {
                let e = self.or()?;
                (self.bump() == Some(")")).then_some(e).ok_or_else(|| "expected `)`".into())
            }
            Some(f) if f.starts_with("fn:") => {
                if self.bump() != Some("(") {
                    return Err(format!("expected `(` after {f}"));
                }
                let mut args = Vec::new();
                if self.peek() == Some(")") {
                    self.i += 1;
                } else {
                    loop {
                        args.push(self.or()?);
                        match self.bump() {
                            Some(",") => continue,
                            Some(")") => break,
                            t => return Err(format!("unexpected {t:?} in {f} arguments")),
                        }
                    }
                }
                Ok(E::Fn(f.to_string(), args))
            }
            Some(a) if !"()<>=!&|+*,".contains(a) => Ok(E::Atom(a.to_string())),
            t => Err(format!("unexpected token {t:?}")),
        }
    }
}

fn parse(s: &str) -> Result<E, String> {
    let mut p = Parser { t: tokenize(s), i: 0 };
    let e = p.or().map_err(|m| format!("cannot parse `{s}`: {m}"))?;
    if p.i != p.t.len() {
        return Err(format!("cannot parse `{s}`: trailing tokens"));
    }
    Ok(e)
}

#[derive(Clone, Debug, PartialEq)]
enum V {
    B(bool),
    N(f64),
    S(String),
    /// Indeterminate: missing operand or unsupported predicate.
    U,
    /// A clause conditioned on a version other than this one (`fn:IsPDFVersion(1.1, ...)` under PDF 2.0): it does
    /// not apply. In a validity predicate (possible values, special cases) it is vacuously true and drops out of
    /// `&&` and `||`; in a `Required` predicate it is false.
    NA,
}

fn to_v(o: &Object) -> V {
    match o {
        Object::Boolean(b) => V::B(*b),
        Object::Integer(i) => V::N(*i as f64),
        Object::Real(r) => V::N(*r as f64),
        Object::Name(n) | Object::String(n, _) => V::S(String::from_utf8_lossy(n).into_owned()),
        Object::Array(_) | Object::Dictionary(_) | Object::Stream(_) => V::B(true),
        Object::Null | Object::Reference(_) => V::U,
    }
}

fn literal(a: &str) -> V {
    match a {
        "true" => V::B(true),
        "false" => V::B(false),
        _ => a.parse().map(V::N).unwrap_or_else(|_| V::S(a.to_string())),
    }
}

fn eq_literal(v: &V, lit: &str) -> bool {
    match (v, literal(lit)) {
        (V::N(x), V::N(y)) => (x - y).abs() < 1e-9,
        (V::S(x), _) => x == lit,
        (a, b) => *a == b,
    }
}

/// Evaluation context: the container holding the current key, its ancestors
/// (for `parent::`), the trailer (for `trailer::`) and the current key's value.
struct Cx<'a> {
    doc: &'a Document,
    trailer: &'a Object,
    size: usize,
    cur: &'a Object,
    parents: &'a [&'a Object],
    model: &'a Model,
    val: Option<&'a Object>,
}

fn dict_of(o: &Object) -> Option<&Dictionary> {
    match o {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

/// Of several candidate models, those whose `Subtype` row lists the object's own `Subtype` (a `Type1` font is not
/// a `Type0` font), or all of them when none does. Counting errors alone prefers the model with fewer required keys.
fn by_subtype<'m>(obj: &Object, cands: Vec<&'m Model>) -> Vec<&'m Model> {
    let Some(sub) = dict_of(obj).and_then(|d| d.get(b"Subtype").ok()).and_then(|o| o.as_name().ok()) else { return cands };
    let sub = String::from_utf8_lossy(sub);
    let hit: Vec<&Model> = cands
        .iter()
        .copied()
        .filter(|m| m.rows.iter().find(|r| r.key == "Subtype").is_some_and(|r| split_top(strip_brackets(r.possible.trim()), ',').into_iter().any(|i| unwrap_ver(i) == Some(&*sub))))
        .collect();
    if hit.is_empty() { cands } else { hit }
}

impl<'a> Cx<'a> {
    fn deref(&self, o: &'a Object) -> Option<&'a Object> {
        self.doc.dereference(o).ok().map(|x| x.1).filter(|x| !matches!(x, Object::Null))
    }

    fn get(&self, o: &'a Object, seg: &str) -> Option<&'a Object> {
        if seg == "*" {
            // A wildcard segment (`AP::N::*`) names any entry that is present.
            return match o {
                // A stream's own keys (`Length`, `Filter`) are not entries of a subdictionary.
                Object::Stream(_) => None,
                Object::Array(a) => a.iter().find_map(|x| self.deref(x)),
                o => dict_of(o)?.iter().find_map(|(_, x)| self.deref(x)),
            };
        }
        if let Object::Array(a) = o {
            return a.get(seg.parse::<usize>().ok()?).and_then(|x| self.deref(x));
        }
        let d = dict_of(o)?;
        let seg = if seg == "Catalog" && std::ptr::eq(o, self.trailer) { "Root" } else { seg };
        d.get(seg.as_bytes()).ok().and_then(|x| self.deref(x))
    }

    fn resolve(&self, path: &str) -> Option<&'a Object> {
        let (mut cur, mut up) = (self.cur, self.parents.len());
        for s in path.split("::") {
            match s.trim_start_matches('@') {
                "trailer" => cur = self.trailer,
                "parent" => {
                    up = up.checked_sub(1)?;
                    cur = self.parents[up];
                }
                s => cur = self.get(cur, s)?,
            }
        }
        Some(cur)
    }

    fn value(&self, path: &str) -> V {
        match self.resolve(path) {
            Some(o) => to_v(o),
            None if !path.contains("::") => self
                .model
                .row(path.trim_start_matches('@'))
                .filter(|r| !r.default.is_empty() && !r.default.contains(['@', '[', '(']))
                .map(|r| literal(&r.default))
                .unwrap_or(V::U),
            None => V::U,
        }
    }

    fn key_path<'e>(&self, e: &'e E) -> Result<&'e str, String> {
        match e {
            E::Atom(a) => Ok(a.trim_start_matches('@')),
            _ => Err(format!("expected a key, got {e:?}")),
        }
    }

    fn bits(&self) -> Result<u32, String> {
        match self.val {
            Some(Object::Integer(i)) if (0..=u32::MAX as i64).contains(i) => Ok(*i as u32),
            v => Err(format!("bit predicate on non-32-bit integer {v:?}")),
        }
    }

    fn num(&self, e: &E) -> Result<f64, String> {
        match e {
            E::Atom(a) => a.parse().map_err(|_| format!("expected a number, got `{a}`")),
            _ => Err(format!("expected a number, got {e:?}")),
        }
    }

    fn ev(&self, e: &E) -> Result<V, String> {
        match e {
            // `@Key`, `parent::@Key`, `trailer::Catalog::@Key`: a value lookup.
            E::Atom(a) if a.rsplit("::").next().is_some_and(|s| s.starts_with('@')) => Ok(self.value(a)),
            E::Atom(a) => Ok(literal(a)),
            E::Bin(op, l, r) => {
                let (l, r) = (self.ev(l)?, self.ev(r)?);
                Ok(match (op.as_str(), &l, &r) {
                    ("&&" | "||", V::NA, other) | ("&&" | "||", other, V::NA) => other.clone(),
                    (_, V::NA, _) | (_, _, V::NA) => V::NA,
                    ("&&", V::B(false), _) | ("&&", _, V::B(false)) => V::B(false),
                    ("&&", V::B(true), V::B(true)) => V::B(true),
                    ("||", V::B(true), _) | ("||", _, V::B(true)) => V::B(true),
                    ("||", V::B(false), V::B(false)) => V::B(false),
                    ("&&" | "||", _, _) => V::U,
                    (_, V::U, _) | (_, _, V::U) => V::U,
                    ("==", a, b) => V::B(a == b),
                    ("!=", a, b) => V::B(a != b),
                    (op, V::N(a), V::N(b)) => match op {
                        "<" => V::B(a < b),
                        "<=" => V::B(a <= b),
                        ">" => V::B(a > b),
                        ">=" => V::B(a >= b),
                        "+" => V::N(a + b),
                        "-" => V::N(a - b),
                        "*" => V::N(a * b),
                        "mod" => V::N(a % b),
                        _ => return Err(format!("unknown operator {op}")),
                    },
                    _ => return Err(format!("operator {op} on {l:?}, {r:?}")),
                })
            }
            E::Fn(name, args) => self.call(name, args),
        }
    }

    fn call(&self, name: &str, args: &[E]) -> Result<V, String> {
        let n = args.len();
        let ver = |i: usize| self.num(&args[i]);
        Ok(match (name, n) {
            ("fn:Eval" | "fn:IsRequired", 1) => self.ev(&args[0])?,
            ("fn:Not", 1) => match self.ev(&args[0])? {
                V::B(b) => V::B(!b),
                v => v,
            },
            ("fn:SinceVersion", 1) => V::B(PDF_VERSION >= ver(0)?),
            ("fn:SinceVersion", 2) if PDF_VERSION >= ver(0)? => self.ev(&args[1])?,
            ("fn:SinceVersion", 2) => V::NA,
            ("fn:BeforeVersion", 1) => V::B(PDF_VERSION < ver(0)?),
            ("fn:BeforeVersion", 2) if PDF_VERSION < ver(0)? => self.ev(&args[1])?,
            ("fn:BeforeVersion", 2) => V::NA,
            ("fn:IsPDFVersion", 1) => V::B(PDF_VERSION == ver(0)?),
            ("fn:IsPDFVersion", 2) if PDF_VERSION == ver(0)? => self.ev(&args[1])?,
            ("fn:IsPDFVersion", 2) => V::NA,
            // No extensions are declared, so extension-only rules never apply.
            ("fn:Extension", 1 | 2) => V::B(false),
            // `fn:Ignore(cond)` only says when a value is not checked; nothing else is required of it.
            ("fn:Ignore", 1) => {
                self.ev(&args[0])?;
                V::B(true)
            }
            ("fn:IsPresent", 1) => match &args[0] {
                E::Atom(a) if !a.starts_with('@') => V::B(self.resolve(a).is_some()),
                // `fn:IsPresent(@Key>0)` says the key is there and the comparison holds. A key that is absent and has no
                // default (`SMaskInData` of an image) makes the comparison indeterminate, but it is not present.
                cond @ E::Bin(_, l, _) => match self.ev(cond)? {
                    V::U if matches!(&**l, E::Atom(a) if a.starts_with('@') && self.resolve(a).is_none()) => V::B(false),
                    v => v,
                },
                cond => self.ev(cond)?,
            },
            ("fn:IsPresent", 2) => match self.resolve(self.key_path(&args[0])?) {
                Some(_) => self.ev(&args[1])?,
                None => V::B(true),
            },
            ("fn:ArrayLength", 1) => match self.resolve(self.key_path(&args[0])?) {
                Some(Object::Array(a)) => V::N(a.len() as f64),
                Some(o) => return Err(format!("ArrayLength of non-array {o:?}")),
                None => V::U,
            },
            ("fn:StringLength", 1) => match self.resolve(self.key_path(&args[0])?) {
                Some(Object::String(s, _)) => V::N(s.len() as f64),
                Some(o) => return Err(format!("StringLength of non-string {o:?}")),
                None => V::U,
            },
            ("fn:Contains", 2) => {
                let lit = self.key_path(&args[1])?;
                match self.resolve(self.key_path(&args[0])?) {
                    Some(Object::Array(a)) => V::B(a.iter().any(|x| self.deref(x).is_some_and(|x| eq_literal(&to_v(x), lit)))),
                    Some(o) => V::B(eq_literal(&to_v(o), lit)),
                    None => V::B(false),
                }
            }
            ("fn:BitClear" | "fn:BitSet", 1) => {
                let set = self.bits()? >> (ver(0)? as u32 - 1) & 1 == 1;
                V::B(set == (name == "fn:BitSet"))
            }
            ("fn:BitsClear" | "fn:BitsSet", 2) => {
                let (lo, hi) = (ver(0)? as u32, ver(1)? as u32);
                let mask = ((1u64 << (hi - lo + 1)) - 1) as u32;
                let field = (self.bits()? as u64 >> (lo - 1)) as u32 & mask;
                V::B(if name == "fn:BitsSet" { field == mask } else { field == 0 })
            }
            ("fn:NotStandard14Font", 0) => {
                let d = dict_of(self.cur).ok_or("NotStandard14Font outside a dictionary")?;
                let is = |k: &[u8], v: &str| d.get(k).ok().and_then(|o| o.as_name().ok()) == Some(v.as_bytes());
                let base = d.get(b"BaseFont").ok().and_then(|o| o.as_name().ok()).unwrap_or_default();
                V::B(!(is(b"Type", "Font") && is(b"Subtype", "Type1") && STD14.iter().any(|s| s.as_bytes() == base)))
            }
            ("fn:FileSize", 0) => V::N(self.size as f64),
            // Strings can only be encrypted when the trailer has /Encrypt.
            ("fn:AlwaysUnencrypted", 0) if self.resolve("trailer::Encrypt").is_none() => V::B(true),
            // Exact when the document has no structure tree / name tree to look in.
            ("fn:InNameTree", 1) if self.resolve(self.key_path(&args[0])?).is_none() => V::B(false),
            ("fn:PageContainsStructContentItems" | "fn:ImageIsStructContentItem", 0)
                if self.resolve("trailer::Catalog::StructTreeRoot").is_none() =>
            {
                V::B(false)
            }
            // A page has structure content items when its content stream holds a marked-content sequence with an
            // MCID (an object reference needs the annotation's own `StructParent`, which this crate always writes).
            ("fn:PageContainsStructContentItems", 0) => {
                let d = dict_of(self.cur).ok_or("PageContainsStructContentItems outside a page")?;
                let mut streams = Vec::new();
                match d.get(b"Contents").ok().and_then(|c| self.deref(c)) {
                    Some(Object::Array(a)) => streams.extend(a.iter().filter_map(|x| self.deref(x))),
                    Some(o) => streams.push(o),
                    None => {}
                }
                V::B(streams.iter().any(|o| match o {
                    Object::Stream(s) => {
                        let c = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
                        c.windows(5).any(|w| w == b"/MCID")
                    }
                    _ => false,
                }))
            }
            // An image is a structure content item when an object reference names it. This crate tags images as
            // marked content (`MCR`) and never writes an `OBJR` for an image, only for link annotations.
            ("fn:ImageIsStructContentItem", 0) => V::B(false),
            _ => return Err(format!("unsupported predicate {name} with {n} argument(s)")),
        })
    }

    /// Evaluates a predicate cell that must hold; `Err` explains why it does not.
    fn holds(&self, src: &str) -> Result<(), String> {
        match self.ev(&parse(src)?)? {
            V::NA => Ok(()),
            V::B(true) => Ok(()),
            V::B(false) => Err(format!("violates `{src}`")),
            v => Err(format!("cannot decide `{src}` (got {v:?})")),
        }
    }

    /// Evaluates a predicate that says what is valid (a possible value): a version-conditioned clause that does
    /// not apply to PDF 2.0 is vacuously true, as in a requirement of an older version that no longer binds.
    fn valid(&self, src: &str) -> Result<bool, String> {
        match self.ev(&parse(src)?)? {
            V::B(b) => Ok(b),
            V::NA => Ok(true),
            v => Err(format!("cannot decide `{src}` (got {v:?})")),
        }
    }

    fn truth(&self, src: &str) -> Result<bool, String> {
        match src {
            "TRUE" => Ok(true),
            "FALSE" | "" => Ok(false),
            _ => match self.ev(&parse(src)?)? {
                V::B(b) => Ok(b),
                // A condition that applies only to another version is not met.
                V::NA => Ok(false),
                v => Err(format!("cannot decide `{src}` (got {v:?})")),
            },
        }
    }
}

fn numeric(o: &Object) -> bool {
    matches!(o, Object::Integer(_) | Object::Real(_))
}

fn type_ok(t: &str, o: &Object) -> bool {
    match (t, o) {
        ("boolean", Object::Boolean(_))
        | ("integer" | "bitmask", Object::Integer(_))
        | ("name", Object::Name(_))
        | ("string" | "string-byte" | "string-text", Object::String(..))
        | ("dictionary" | "name-tree" | "number-tree", Object::Dictionary(_))
        | ("stream", Object::Stream(_))
        | ("array", Object::Array(_))
        | ("null", Object::Null) => true,
        ("number", o) => numeric(o),
        ("string-ascii", Object::String(s, _)) => s.is_ascii(),
        ("date", Object::String(s, _)) => s.starts_with(b"D:"),
        ("rectangle", Object::Array(a)) => a.len() == 4 && a.iter().all(numeric),
        ("matrix", Object::Array(a)) => a.len() == 6 && a.iter().all(numeric),
        _ => false,
    }
}

struct Child<'a> {
    obj: &'a Object,
    id: Option<ObjectId>,
    cands: Vec<String>,
    path: String,
}

struct Walker<'a> {
    doc: &'a Document,
    models: &'a HashMap<String, Model>,
    trailer: &'a Object,
    size: usize,
    errs: Vec<String>,
    seen: HashSet<(ObjectId, String)>,
    /// Number and name tree nodes reached (they are checked by `tree`, not against a model).
    tree_nodes: std::cell::RefCell<Vec<ObjectId>>,
}

impl<'a> Walker<'a> {
    fn deref(&self, o: &'a Object) -> Option<&'a Object> {
        self.doc.dereference(o).ok().map(|x| x.1).filter(|x| !matches!(x, Object::Null))
    }

    fn visit(&mut self, mut c: Child<'a>, parents: &mut Vec<&'a Object>) {
        // A widget annotation is also a form field when it has a field's keys: check it against the merged models.
        let is_widget = dict_of(c.obj).is_some_and(|d| d.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Widget".as_slice()));
        if is_widget && c.cands.iter().any(|n| n == "AnnotWidget" || n.starts_with("Field")) {
            let merged: Vec<String> = MERGED_FIELDS.iter().map(|f| format!("AnnotWidget+{f}")).filter(|n| self.models.contains_key(n)).collect();
            if !merged.is_empty() {
                c.cands = merged;
            }
        }
        let vendored: Vec<&'a Model> = c.cands.iter().filter_map(|n| self.models.get(n)).collect();
        let vendored = by_subtype(c.obj, vendored);
        let model = match vendored.len() {
            0 => {
                self.errs.push(format!("{}: links to {:?}, none of which is vendored", c.path, c.cands));
                return;
            }
            1 => vendored[0],
            // Several possible models (e.g. page tree node vs page): the one the object satisfies; if none does,
            // the closest one reports its errors. Models that fit equally well are told apart by how well the
            // linked children fit their own first model (a structure destination and a page destination differ
            // only in what element 0 is).
            _ => {
                let own: Vec<usize> = vendored.iter().map(|m| self.check(c.obj, m, &c.path, parents).0.len()).collect();
                let best = *own.iter().min().unwrap();
                let tied: Vec<&&Model> = vendored.iter().zip(&own).filter(|(_, n)| **n == best).map(|(m, _)| m).collect();
                **tied
                    .iter()
                    .min_by_key(|m| {
                        self.check(c.obj, m, &c.path, parents)
                            .1
                            .iter()
                            .map(|k| k.cands.iter().filter_map(|n| self.models.get(n)).map(|km| self.check(k.obj, km, &k.path, parents).0.len()).min().unwrap_or(0))
                            .sum::<usize>()
                    })
                    .unwrap()
            }
        };
        if let Some(id) = c.id {
            if !self.seen.insert((id, model.name.clone())) {
                return;
            }
        }
        // `_UniversalDictionary` and `_UniversalArray` stand for any object (an `OBJR` may name any annotation or
        // form): nothing is checked inside, the object has its own model where it is used.
        if model.name.starts_with("_Universal") {
            return;
        }
        let (errs, kids) = self.check(c.obj, model, &c.path, parents);
        self.errs.extend(errs);
        parents.push(c.obj);
        for k in kids {
            self.visit(k, parents);
        }
        parents.pop();
    }

    /// Expands a node of a number tree (`numbers`) or name tree (ISO 32000-2 7.9.6/7.9.7): Arlington has no model
    /// for the nodes, only the value models in the row's link. Checks the node's keys, that exactly one of `Kids`
    /// and the leaf array is present, `Limits` (absent on the root, matching the keys on a leaf), and that the
    /// keys ascend; every value becomes a child to check against `cands`.
    #[allow(clippy::too_many_arguments)]
    fn tree(&self, node: &'a Object, id: Option<ObjectId>, numbers: bool, cands: &[String], path: &str, depth: usize, errs: &mut Vec<String>, kids: &mut Vec<Child<'a>>) {
        // The node is checked here, not against a model, but it has been reached.
        self.tree_nodes.borrow_mut().extend(id);
        let Some(d) = dict_of(node) else {
            errs.push(format!("{path}: tree node is not a dictionary"));
            return;
        };
        if depth > 8 {
            errs.push(format!("{path}: tree is deeper than 8 levels"));
            return;
        }
        let leaf: &[u8] = if numbers { b"Nums" } else { b"Names" };
        for (k, _) in d.iter() {
            if k.as_slice() != leaf && k.as_slice() != b"Kids" && k.as_slice() != b"Limits" {
                errs.push(format!("{path}/{}: key not defined in a tree node", String::from_utf8_lossy(k)));
            }
        }
        let (has_kids, has_leaf) = (d.has(b"Kids"), d.has(leaf));
        if has_kids == has_leaf {
            errs.push(format!("{path}: a tree node holds exactly one of Kids and {}", String::from_utf8_lossy(leaf)));
        }
        let limits = d.get(b"Limits").ok().and_then(|l| self.deref(l)).and_then(|l| l.as_array().ok());
        if (depth == 0 && limits.is_some()) || (depth > 0 && limits.is_none()) {
            errs.push(format!("{path}: Limits is {} on a {} node", if depth == 0 { "present" } else { "missing" }, if depth == 0 { "root" } else { "non-root" }));
        }
        if let Some(Object::Array(a)) = d.get(b"Kids").ok().and_then(|k| self.deref(k)) {
            for (j, kid) in a.iter().enumerate() {
                match self.deref(kid) {
                    Some(n) if matches!(kid, Object::Reference(_)) => {
                        let id = if let Object::Reference(r) = kid { Some(*r) } else { None };
                        self.tree(n, id, numbers, cands, &format!("{path}/Kids/{j}"), depth + 1, errs, kids)
                    }
                    _ => errs.push(format!("{path}/Kids/{j}: must be an indirect reference to a tree node")),
                }
            }
        }
        let Some(Object::Array(pairs)) = d.get(leaf).ok().and_then(|k| self.deref(k)) else { return };
        if pairs.len() % 2 != 0 {
            errs.push(format!("{path}/{}: {} entries is not a multiple of 2", String::from_utf8_lossy(leaf), pairs.len()));
        }
        let mut prev: Option<(i64, Vec<u8>)> = None;
        let (mut first, mut last) = (None, None);
        for pair in pairs.chunks_exact(2) {
            let key = match (&pair[0], numbers) {
                (Object::Integer(i), true) => (*i, Vec::new()),
                (Object::String(s, _), false) => (0, s.clone()),
                (k, _) => {
                    errs.push(format!("{path}: tree key {k:?} has the wrong type"));
                    continue;
                }
            };
            if prev.as_ref().is_some_and(|p| *p >= key) {
                errs.push(format!("{path}: tree keys do not ascend at {key:?}"));
            }
            first.get_or_insert_with(|| pair[0].clone());
            last = Some(pair[0].clone());
            if let Some(v) = self.deref(&pair[1]) {
                let id = if let Object::Reference(id) = &pair[1] { Some(*id) } else { None };
                kids.push(Child { obj: v, id, cands: cands.to_vec(), path: format!("{path}/{}/{:?}", String::from_utf8_lossy(leaf), key.0) });
            }
            prev = Some(key);
        }
        if let (Some(l), Some(f), Some(la)) = (limits, first, last) {
            if l.len() != 2 || l[0] != f || l[1] != la {
                errs.push(format!("{path}: Limits {l:?} do not match the first and last keys"));
            }
        }
    }

    fn possible(&self, c: &Cx, pv: &str, val: &Object) -> Result<(), String> {
        let v = to_v(val);
        let mut ok = false;
        for item in split_top(pv, ',') {
            let item = item.trim();
            if item == "*" {
                ok = true;
            } else if let Some(inner) = item.strip_prefix("fn:RequiredValue(").and_then(|x| x.strip_suffix(')')) {
                let a = split_top(inner, ',');
                let [cond, req] = a[..] else { return Err(format!("malformed `{item}`")) };
                if eq_literal(&v, req.trim()) {
                    ok = true;
                } else if c.truth(cond)? {
                    return Err(format!("value {v:?} must be {req} because `{cond}`"));
                }
            } else if item.starts_with("fn:Eval(") {
                ok |= c.valid(item)?;
            } else if let Some(lit) = unwrap_ver(item) {
                if lit.starts_with(['[', '(']) || lit.starts_with("fn:") {
                    return Err(format!("unsupported possible value `{item}`"));
                }
                ok |= eq_literal(&v, lit);
            }
        }
        if ok { Ok(()) } else { Err(format!("value {v:?} not one of [{pv}]")) }
    }

    /// Checks one dictionary, stream or array against `model` without recursing;
    /// returns the errors and the linked children to visit.
    fn check(&self, obj: &'a Object, model: &'a Model, path: &str, parents: &[&'a Object]) -> (Vec<String>, Vec<Child<'a>>) {
        let (mut errs, mut kids) = (Vec::new(), Vec::new());
        let entries: Vec<(String, &'a Object)> = match obj {
            Object::Dictionary(d) => d.iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), v)).collect(),
            Object::Stream(s) => s.dict.iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), v)).collect(),
            Object::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
            o => {
                errs.push(format!("{path}: {} needs a container, found {o:?}", model.name));
                return (errs, kids);
            }
        };
        let cx = |val| Cx { doc: self.doc, trailer: self.trailer, size: self.size, cur: obj, parents, model, val };
        let m = &model.name;
        for (key, raw) in &entries {
            let p = format!("{path}/{key}");
            let Some(row) = model.row(key) else {
                errs.push(format!("{p}: key not defined in {m}"));
                continue;
            };
            // A `null` array element is a value of type `null` and is checked as one; a `null` dictionary entry
            // reads as absent (7.3.7).
            let val = match self.deref(raw) {
                Some(v) => v,
                None if matches!((obj, raw), (Object::Array(_), Object::Null)) => &NULL,
                None => continue,
            };
            if !since_version(&row.since).is_some_and(|v| v <= PDF_VERSION) {
                errs.push(format!("{p}: not in PDF 2.0 (SinceVersion `{}` in {m})", row.since));
                continue;
            }
            if row.deprecated.parse::<f64>().is_ok_and(|d| d <= PDF_VERSION) {
                errs.push(format!("{p}: deprecated in PDF {}", row.deprecated));
            }
            let types = split_top(&row.types, ';');
            let n = types.len();
            let Some(i) = types.iter().position(|t| unwrap_ver(t).is_some_and(|t| type_ok(t, val))) else {
                errs.push(format!("{p}: {val:?} is not of type `{}` ({m})", row.types));
                continue;
            };
            let c = cx(Some(val));
            let is_ref = matches!(raw, Object::Reference(_));
            match cell(&row.indirect, i, n) {
                "TRUE" if !is_ref => errs.push(format!("{p}: must be an indirect reference ({m})")),
                "TRUE" | "FALSE" => {}
                s => {
                    let (direct, arg) = match (s.strip_prefix("fn:MustBeDirect("), s.strip_prefix("fn:MustBeIndirect(")) {
                        (Some(a), _) => (true, a),
                        (_, Some(a)) => (false, a),
                        _ => (true, "\u{0}"),
                    };
                    let arg = arg.strip_suffix(')').unwrap_or("\u{0}");
                    match if arg.is_empty() { Ok(true) } else { c.truth(arg) } {
                        Ok(true) if is_ref == direct => {
                            errs.push(format!("{p}: must be {} ({m}: {s})", if direct { "direct" } else { "indirect" }))
                        }
                        Ok(_) => {}
                        Err(e) => errs.push(format!("{p}: IndirectReference `{s}`: {e}")),
                    }
                }
            }
            let pv = cell(&row.possible, i, n);
            if !pv.is_empty() {
                if let Err(e) = self.possible(&c, pv, val) {
                    errs.push(format!("{p}: {e} ({m})"));
                }
            }
            let sc = cell(&row.special, i, n);
            if let Some(cond) = sc.strip_prefix("fn:Ignore(").and_then(|x| x.strip_suffix(')')) {
                match if cond.is_empty() { Ok(true) } else { c.truth(cond) } {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) => errs.push(format!("{p}: {e} ({m})")),
                }
            } else if !sc.is_empty() {
                if let Err(e) = c.holds(sc) {
                    errs.push(format!("{p}: {e} ({m})"));
                }
            }
            if matches!(val, Object::Array(_) | Object::Dictionary(_) | Object::Stream(_)) {
                let ty = unwrap_ver(types[i]).unwrap_or_default();
                let cands: Vec<String> = split_top(cell(&row.link, i, n), ',')
                    .into_iter()
                    .filter_map(unwrap_ver)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                if !cands.is_empty() {
                    if matches!(ty, "number-tree" | "name-tree") {
                        let node = if let Object::Reference(id) = raw { Some(*id) } else { None };
                        self.tree(val, node, ty == "number-tree", &cands, &p, 0, &mut errs, &mut kids);
                        continue;
                    }
                    let id = if let Object::Reference(id) = raw { Some(*id) } else { None };
                    kids.push(Child { obj: val, id, cands, path: p });
                } else if !matches!(ty, "rectangle" | "matrix") {
                    errs.push(format!("{p}: type `{ty}` has no link to check its contents ({m})"));
                }
            }
        }
        let group = model.group_len();
        let group_required = model.rows.iter().any(|r| r.key.ends_with('*') && r.key.len() > 1 && r.required == "TRUE");
        if group > 0 && (entries.len() % group != 0 || (entries.is_empty() && group_required)) {
            errs.push(format!("{path}: {} entries is not a multiple of the {group} the repeating group of {m} holds", entries.len()));
        }
        let c = cx(None);
        for row in &model.rows {
            if row.key == "*" || row.key.ends_with('*') && row.key.len() > 1 || !since_version(&row.since).is_some_and(|v| v <= PDF_VERSION) {
                continue;
            }
            // A `null` array element is present: it only reads as absent through `resolve`.
            if (matches!(obj, Object::Array(a) if row.key.parse::<usize>().is_ok_and(|i| i < a.len())))
                || c.resolve(&row.key).is_some()
                || (row.inheritable && parents.iter().any(|p| dict_of(p).is_some_and(|d| d.has(row.key.as_bytes()))))
            {
                continue;
            }
            match c.truth(&row.required) {
                Ok(true) => errs.push(format!("{path}/{}: required by {m} but missing", row.key)),
                Ok(false) => {}
                Err(e) => errs.push(format!("{path}/{}: Required `{}`: {e}", row.key, row.required)),
            }
        }
        (errs, kids)
    }
}

/// Every Arlington violation found in `bytes`, walking from the trailer.
pub fn arlington_errors(bytes: &[u8]) -> Vec<String> {
    static MODELS: std::sync::LazyLock<HashMap<String, Model>> = std::sync::LazyLock::new(load_models);
    let models = &*MODELS;
    let doc = match Document::load_mem(bytes) {
        Ok(d) => d,
        Err(e) => return vec![format!("lopdf cannot parse the file: {e}")],
    };
    let mut errs = Vec::new();
    if !bytes.starts_with(b"%PDF-2.0") || doc.version != "2.0" {
        errs.push(format!("header is not %PDF-2.0 (lopdf read {:?})", doc.version));
    }
    let trailer = Object::Dictionary(doc.trailer.clone());
    let mut w = Walker { doc: &doc, models: &models, trailer: &trailer, size: bytes.len(), errs, seen: HashSet::new(), tree_nodes: Default::default() };
    let root = Child { obj: &trailer, id: None, cands: vec!["FileTrailer".into()], path: "trailer".into() };
    w.visit(root, &mut Vec::new());
    // Objects the walk never reached were never checked against any model.
    let mut reached: HashSet<ObjectId> = w.seen.iter().map(|(id, _)| *id).collect();
    reached.extend(w.tree_nodes.borrow().iter().copied());
    for id in doc.objects.keys().filter(|id| !reached.contains(id)) {
        w.errs.push(format!("object {} {} R is not reachable from the trailer, so it was not checked", id.0, id.1));
    }
    w.errs
}

/// Panics with the full list when `bytes` has any Arlington or content-stream violation.
pub fn assert_conformant(name: &str, bytes: &[u8]) {
    let mut errs = arlington_errors(bytes);
    errs.extend(content::content_errors(bytes));
    assert!(errs.is_empty(), "{name}: {} conformance violation(s):\n  {}", errs.len(), errs.join("\n  "));
}

// ---------------------------------------------------------------------------------------------------------
// Helpers shared by the annotation and form tests
// ---------------------------------------------------------------------------------------------------------

/// `qpdf --check` on `bytes`, written to `target/test-pdfs/<name>.pdf`.
pub fn qpdf_check(name: &str, bytes: &[u8]) {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = std::process::Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Arlington and content-stream conformance plus `qpdf --check`.
pub fn check_all(name: &str, bytes: &[u8]) {
    assert_conformant(name, bytes);
    qpdf_check(name, bytes);
}

pub fn load(bytes: &[u8]) -> Document {
    Document::load_mem(bytes).expect("lopdf loads the PDF")
}

/// Follows a reference.
pub fn deref<'a>(d: &'a Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => d.get_object(*id).expect("reference resolves"),
        o => o,
    }
}

pub fn num(o: &Object) -> f32 {
    match o {
        Object::Integer(i) => *i as f32,
        Object::Real(r) => *r,
        other => panic!("expected a number, got {other:?}"),
    }
}

pub fn nums(d: &Document, o: &Object) -> Vec<f32> {
    deref(d, o).as_array().expect("an array").iter().map(|x| num(deref(d, x))).collect()
}

pub fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.011
}

/// The name a `Name` object holds.
pub fn name(o: &Object) -> String {
    String::from_utf8_lossy(o.as_name().expect("a name")).into_owned()
}

/// `(id, dictionary)` of each entry of the `/Annots` of 1-based page `n`, in order.
pub fn page_annots(d: &Document, n: u32) -> Vec<(ObjectId, Dictionary)> {
    let page = d.get_object(d.get_pages()[&n]).unwrap().as_dict().unwrap();
    match page.get(b"Annots") {
        Ok(a) => deref(d, a)
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let id = r.as_reference().expect("Annots holds references");
                (id, d.get_object(id).unwrap().as_dict().unwrap().clone())
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// The annotations of page `n` whose `/Subtype` is `subtype`.
pub fn annots_of(d: &Document, n: u32, subtype: &str) -> Vec<Dictionary> {
    page_annots(d, n).into_iter().map(|(_, a)| a).filter(|a| name(a.get(b"Subtype").unwrap()) == subtype).collect()
}

/// The decompressed content of a stream object (or the stream the reference names).
pub fn stream_text(d: &Document, o: &Object) -> String {
    match deref(d, o) {
        Object::Stream(s) => String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned(),
        other => panic!("expected a stream, got {other:?}"),
    }
}

pub fn catalog(d: &Document) -> Dictionary {
    let root = d.trailer.get(b"Root").unwrap().as_reference().unwrap();
    d.get_object(root).unwrap().as_dict().unwrap().clone()
}

/// Every object reference (`OBJR`) in the structure tree: `(element, its /S, annotation object, page object)`.
pub fn objr_refs(d: &Document) -> Vec<(ObjectId, String, ObjectId, ObjectId)> {
    let mut out = Vec::new();
    for (id, o) in &d.objects {
        let Ok(dict) = o.as_dict() else { continue };
        if dict.get(b"Type").ok().and_then(|t| t.as_name().ok()) != Some(b"StructElem".as_slice()) {
            continue;
        }
        let kids: Vec<&Object> = match dict.get(b"K") {
            Ok(Object::Array(a)) => a.iter().collect(),
            Ok(o) => vec![o],
            Err(_) => vec![],
        };
        for k in kids {
            if let Object::Dictionary(kd) = k {
                if kd.get(b"Type").ok().and_then(|t| t.as_name().ok()) == Some(b"OBJR".as_slice()) {
                    out.push((*id, name(dict.get(b"S").unwrap()), kd.get(b"Obj").unwrap().as_reference().unwrap(), kd.get(b"Pg").unwrap().as_reference().unwrap()));
                }
            }
        }
    }
    out.sort();
    out
}

/// The parent tree's entries that are a single element (the annotation keys): `key -> element`.
pub fn parent_tree_elements(d: &Document) -> std::collections::BTreeMap<i64, ObjectId> {
    let root = d.get_object(catalog(d).get(b"StructTreeRoot").unwrap().as_reference().unwrap()).unwrap().as_dict().unwrap().clone();
    let tree = deref(d, root.get(b"ParentTree").unwrap()).as_dict().unwrap();
    let mut out = std::collections::BTreeMap::new();
    let nums = tree.get(b"Nums").unwrap().as_array().unwrap();
    for pair in nums.chunks(2) {
        if let Object::Reference(r) = &pair[1] {
            out.insert(pair[0].as_i64().unwrap(), *r);
        }
    }
    out
}

/// `/S` of each child of the `Document` element, in order, with its object id.
pub fn document_children(d: &Document) -> Vec<(ObjectId, String)> {
    let root = d.get_object(catalog(d).get(b"StructTreeRoot").unwrap().as_reference().unwrap()).unwrap().as_dict().unwrap().clone();
    let doc_id = match root.get(b"K").unwrap() {
        Object::Array(a) => a[0].as_reference().unwrap(),
        o => o.as_reference().unwrap(),
    };
    let doc = d.get_object(doc_id).unwrap().as_dict().unwrap();
    doc.get(b"K")
        .map(|k| k.as_array().unwrap().iter().map(|r| r.as_reference().unwrap()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|id| (id, name(d.get_object(id).unwrap().as_dict().unwrap().get(b"S").unwrap())))
        .collect()
}

/// Object numbers the font resources of the pages reach, transitively (a Type0 font, its descendant, descriptor,
/// font file and `ToUnicode` map).
pub fn font_objects(doc: &Document) -> std::collections::BTreeSet<ObjectId> {
    fn refs(o: &Object, out: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(r) => out.push(*r),
            Object::Array(a) => a.iter().for_each(|x| refs(x, out)),
            Object::Dictionary(d) => d.iter().for_each(|(_, x)| refs(x, out)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, x)| refs(x, out)),
            _ => {}
        }
    }
    let mut todo = Vec::new();
    for pid in doc.get_pages().values() {
        let page = doc.get_object(*pid).unwrap().as_dict().unwrap();
        if let Some(fonts) = page.get(b"Resources").ok().and_then(|r| r.as_dict().ok()).and_then(|r| r.get(b"Font").ok()) {
            refs(fonts, &mut todo);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            refs(doc.get_object(id).unwrap(), &mut todo);
        }
    }
    seen
}

/// The Arlington violations of `bytes` other than those inside the page font resources: the vendored models have
/// none for Type0 and CID fonts (decisions 26 and 33 of the decision log).
pub fn arlington_without_fonts(bytes: &[u8]) -> Vec<String> {
    let doc = load(bytes);
    let fonts = font_objects(&doc);
    arlington_errors(bytes)
        .into_iter()
        .filter(|e| {
            let unreached = e.strip_prefix("object ").and_then(|r| r.split(' ').next()).and_then(|n| n.parse::<u32>().ok());
            !(e.contains("/Resources/Font/") || unreached.is_some_and(|n| fonts.iter().any(|f| f.0 == n)))
        })
        .collect()
}
