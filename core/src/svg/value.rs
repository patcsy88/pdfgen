//! Parsers for SVG attribute and property values (SVG 1.1 grammar subset).
//!
//! Every number is a finite `f64`; anything that parses to NaN or infinity
//! (`1e999`, a sum that overflows) is an error. All functions are total: no
//! input makes them panic.

/// Affine matrix `[a c e; b d f; 0 0 1]` in the column-vector convention.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Matrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Matrix {
    pub(crate) const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// `self * o`: `o` is applied first, then `self`.
    pub(crate) fn mul(self, o: Matrix) -> Matrix {
        Matrix {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }

    pub(crate) fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    fn is_finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f].iter().all(|v| v.is_finite())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Paint {
    None,
    CurrentColor,
    /// Components in `0..=1`.
    Rgb(f64, f64, f64),
    /// `url(#id)`: a paint server of this file.
    Url(std::sync::Arc<str>),
}

const MAX_NUMBERS: usize = 1_000_000;
const MAX_TRANSFORMS: usize = 64;
const MAX_DASHES: usize = 32;

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Index of the first non-whitespace byte at or after `i` (or `b.len()`).
pub(crate) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|&c| is_ws(c)) {
        i += 1;
    }
    i
}

fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'))
}

/// A short, printable excerpt of `s` for error messages.
fn snippet(s: &str) -> String {
    let mut out: String = s.chars().take(40).collect();
    if s.chars().nth(40).is_some() {
        out.push('…');
    }
    out
}

fn is_digit_at(b: &[u8], i: usize) -> bool {
    b.get(i).is_some_and(u8::is_ascii_digit)
}

/// Scans one SVG number starting exactly at `start`:
/// `[+-]digits[.digits][e[+-]digits]`, `.5`, `1.`. Returns the value and the
/// index after it. An `e` not followed by digits is not part of the number.
/// The error is a short reason without position.
pub(crate) fn scan_number(b: &[u8], start: usize) -> Result<(f64, usize), String> {
    let mut i = start;
    if matches!(b.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_start = i;
    while is_digit_at(b, i) {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if b.get(i) == Some(&b'.') {
        let mut k = i + 1;
        while is_digit_at(b, k) {
            k += 1;
        }
        frac_digits = k - i - 1;
        if int_digits > 0 || frac_digits > 0 {
            i = k;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return Err("expected a number".to_string());
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut k = i + 1;
        if matches!(b.get(k), Some(b'+' | b'-')) {
            k += 1;
        }
        if is_digit_at(b, k) {
            while is_digit_at(b, k) {
                k += 1;
            }
            i = k;
        }
    }
    let text = std::str::from_utf8(&b[start..i]).map_err(|_| "expected a number".to_string())?;
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok((v, i)),
        Ok(_) => Err("number out of range".to_string()),
        Err(_) => Err("expected a number".to_string()),
    }
}

/// A number followed by an optional unit; the value is returned in px.
fn scan_length(b: &[u8], start: usize) -> Result<(f64, usize), String> {
    let (v, mut i) = scan_number(b, start)?;
    let unit_start = i;
    while b.get(i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'%') {
        i += 1;
    }
    let factor = match &b[unit_start..i] {
        b"" | b"px" => 1.0,
        b"pt" => 4.0 / 3.0,
        b"pc" => 16.0,
        b"in" => 96.0,
        b"cm" => 96.0 / 2.54,
        b"mm" => 96.0 / 25.4,
        other => {
            return Err(format!("unsupported unit \"{}\"", String::from_utf8_lossy(other)));
        }
    };
    let px = v * factor;
    if px.is_finite() {
        Ok((px, i))
    } else {
        Err("length out of range".to_string())
    }
}

pub(crate) fn parse_length(s: &str) -> Result<f64, String> {
    let t = trim(s);
    let (v, end) = scan_length(t.as_bytes(), 0).map_err(|e| format!("invalid length \"{}\": {e}", snippet(s)))?;
    if end != t.len() {
        return Err(format!("invalid length \"{}\": unexpected trailing text", snippet(s)));
    }
    Ok(v)
}

pub(crate) fn parse_number(s: &str) -> Result<f64, String> {
    let t = trim(s);
    let (v, end) = scan_number(t.as_bytes(), 0).map_err(|e| format!("invalid number \"{}\": {e}", snippet(s)))?;
    if end != t.len() {
        return Err(format!("invalid number \"{}\": unexpected trailing text", snippet(s)));
    }
    Ok(v)
}

type Scanner = fn(&[u8], usize) -> Result<(f64, usize), String>;

/// Whitespace/comma separated list; `scan` reads one item. At most one comma
/// between items, none leading or trailing, at most `max` items.
fn parse_list(
    s: &str,
    what: &str,
    max: usize,
    scan: Scanner,
) -> Result<Vec<f64>, String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = skip_ws(b, 0);
    while i < b.len() {
        if out.len() >= max {
            return Err(format!("{what}: more than {max} values"));
        }
        let (v, j) = scan(b, i).map_err(|e| format!("{what}: {e} at offset {i} in \"{}\"", snippet(s)))?;
        out.push(v);
        i = skip_ws(b, j);
        if b.get(i) == Some(&b',') {
            i = skip_ws(b, i + 1);
            if i >= b.len() {
                return Err(format!("{what}: trailing comma in \"{}\"", snippet(s)));
            }
        }
    }
    Ok(out)
}

pub(crate) fn parse_numbers(s: &str) -> Result<Vec<f64>, String> {
    parse_list(s, "number list", MAX_NUMBERS, scan_number)
}

/// `sin`/`cos` of an angle in degrees; multiples of 90 are exact.
pub(crate) fn sin_cos_deg(deg: f64) -> (f64, f64) {
    let r = deg.rem_euclid(360.0);
    if r == 0.0 {
        (0.0, 1.0)
    } else if r == 90.0 {
        (1.0, 0.0)
    } else if r == 180.0 {
        (0.0, -1.0)
    } else if r == 270.0 {
        (-1.0, 0.0)
    } else {
        r.to_radians().sin_cos()
    }
}

// ---- colours ---------------------------------------------------------------

/// The 147 SVG 1.1 colour keywords (lowercase) as 0xRRGGBB.
const COLORS: [(&str, u32); 147] = [
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("grey", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

fn rgb8(r: u8, g: u8, b: u8) -> Paint {
    Paint::Rgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0)
}

fn hex_digit(c: u8) -> Option<u8> {
    char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok())
}

fn parse_hex_color(hex: &[u8]) -> Option<Paint> {
    let d: Vec<u8> = hex.iter().map(|&c| hex_digit(c)).collect::<Option<_>>()?;
    match d[..] {
        [r, g, b] => Some(rgb8(r * 17, g * 17, b * 17)),
        [r1, r2, g1, g2, b1, b2] => Some(rgb8(r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2)),
        _ => None,
    }
}

/// One `rgb()` component: a number in 0..=255 or a percentage, clamped, as 0..=1.
fn rgb_component(s: &str) -> Result<f64, String> {
    let t = trim(s);
    let v = match t.strip_suffix('%') {
        Some(p) => parse_number(p)?.clamp(0.0, 100.0) / 100.0,
        None => parse_number(t)?.clamp(0.0, 255.0) / 255.0,
    };
    Ok(v)
}

pub(crate) fn parse_paint(s: &str) -> Result<Paint, String> {
    let t = trim(s);
    let bad = || format!("invalid color \"{}\"", snippet(s));
    if t.eq_ignore_ascii_case("none") {
        return Ok(Paint::None);
    }
    if t.eq_ignore_ascii_case("currentcolor") {
        return Ok(Paint::CurrentColor);
    }
    if t.eq_ignore_ascii_case("transparent") {
        return Err("color \"transparent\" is not supported (use fill=\"none\")".to_string());
    }
    if t.as_bytes().get(..4).is_some_and(|p| p.eq_ignore_ascii_case(b"url(")) {
        let Some(inner) = t[4..].strip_suffix(')').filter(|i| !i.contains(')')) else {
            return Err(format!("paint servers: a fallback colour after the reference is not supported (\"{}\")", snippet(s)));
        };
        let inner = trim(inner);
        let inner = match inner.as_bytes() {
            [q @ (b'"' | b'\''), .., e] if q == e => trim(&inner[1..inner.len() - 1]),
            _ => inner,
        };
        return match inner.strip_prefix('#') {
            Some(id) if !id.is_empty() && !id.contains(|c: char| c.is_whitespace() || c == '(' || c == '"' || c == '\'') => {
                Ok(Paint::Url(std::sync::Arc::from(id)))
            }
            _ => Err(format!("paint servers: only url(#id) of this file is supported (\"{}\")", snippet(s))),
        };
    }
    if let Some(hex) = t.strip_prefix('#') {
        return parse_hex_color(hex.as_bytes()).ok_or_else(bad);
    }
    if t.as_bytes().get(..4).is_some_and(|p| p.eq_ignore_ascii_case(b"rgb(")) && t.ends_with(')') {
        let inner = &t[4..t.len() - 1];
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 3 {
            return Err(format!("{}: rgb() needs 3 components", bad()));
        }
        let c = |p: &str| rgb_component(p).map_err(|e| format!("{}: {e}", bad()));
        return Ok(Paint::Rgb(c(parts[0])?, c(parts[1])?, c(parts[2])?));
    }
    COLORS
        .iter()
        .find(|(name, _)| t.eq_ignore_ascii_case(name))
        .map(|&(_, v)| rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8))
        .ok_or_else(bad)
}

pub(crate) fn parse_opacity(s: &str) -> Result<f64, String> {
    let t = trim(s);
    let v = match t.strip_suffix('%') {
        Some(p) => parse_number(p).map(|v| v / 100.0),
        None => parse_number(t),
    }
    .map_err(|e| format!("invalid opacity: {e}"))?;
    Ok(v.clamp(0.0, 1.0))
}

// ---- transform -------------------------------------------------------------

fn transform_matrix(name: &str, args: &[f64]) -> Result<Matrix, String> {
    let n = args.len();
    let wrong = |expected: &str| format!("transform \"{name}\" takes {expected} argument(s), got {n}");
    let m = match (name, args) {
        ("matrix", &[a, b, c, d, e, f]) => Matrix { a, b, c, d, e, f },
        ("matrix", _) => return Err(wrong("6")),
        ("translate", &[x]) => Matrix { e: x, ..Matrix::IDENTITY },
        ("translate", &[x, y]) => Matrix { e: x, f: y, ..Matrix::IDENTITY },
        ("translate", _) => return Err(wrong("1 or 2")),
        ("scale", &[s]) => Matrix { a: s, d: s, ..Matrix::IDENTITY },
        ("scale", &[sx, sy]) => Matrix { a: sx, d: sy, ..Matrix::IDENTITY },
        ("scale", _) => return Err(wrong("1 or 2")),
        ("rotate", &[deg]) => rotation(deg, 0.0, 0.0),
        ("rotate", &[deg, cx, cy]) => rotation(deg, cx, cy),
        ("rotate", _) => return Err(wrong("1 or 3")),
        ("skewX", &[deg]) => Matrix { c: tan_deg(deg), ..Matrix::IDENTITY },
        ("skewX", _) => return Err(wrong("1")),
        ("skewY", &[deg]) => Matrix { b: tan_deg(deg), ..Matrix::IDENTITY },
        ("skewY", _) => return Err(wrong("1")),
        _ => return Err(format!("unknown transform \"{name}\"")),
    };
    Ok(m)
}

fn rotation(deg: f64, cx: f64, cy: f64) -> Matrix {
    let (s, c) = sin_cos_deg(deg);
    // translate(cx, cy) * rotate * translate(-cx, -cy)
    Matrix { a: c, b: s, c: -s, d: c, e: cx - c * cx + s * cy, f: cy - s * cx - c * cy }
}

fn tan_deg(deg: f64) -> f64 {
    let r = deg.rem_euclid(180.0);
    if r == 0.0 {
        0.0
    } else {
        r.to_radians().tan()
    }
}

pub(crate) fn parse_transform(s: &str) -> Result<Matrix, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut m = Matrix::IDENTITY;
    let mut count = 0;
    loop {
        i = skip_ws(b, i);
        if i >= b.len() {
            return Ok(m);
        }
        let name_start = i;
        while b.get(i).is_some_and(u8::is_ascii_alphabetic) {
            i += 1;
        }
        let name = &s[name_start..i];
        if name.is_empty() {
            return Err(format!("transform: expected a transform name at offset {name_start} in \"{}\"", snippet(s)));
        }
        i = skip_ws(b, i);
        if b.get(i) != Some(&b'(') {
            return Err(format!("transform \"{name}\": expected '(' at offset {i} in \"{}\"", snippet(s)));
        }
        i += 1;
        let Some(len) = b[i..].iter().position(|&c| c == b')') else {
            return Err(format!("transform \"{name}\": missing ')' in \"{}\"", snippet(s)));
        };
        count += 1;
        if count > MAX_TRANSFORMS {
            return Err(format!("transform: more than {MAX_TRANSFORMS} transforms"));
        }
        let what = format!("transform \"{name}\"");
        let args = parse_list(&s[i..i + len], &what, 6, scan_number)?;
        let t = transform_matrix(name, &args)?;
        m = m.mul(t);
        if !t.is_finite() || !m.is_finite() {
            return Err(format!("transform \"{name}\": result out of range"));
        }
        i += len + 1;
        i = skip_ws(b, i);
        if b.get(i) == Some(&b',') {
            i = skip_ws(b, i + 1);
            if i >= b.len() {
                return Err(format!("transform: trailing comma in \"{}\"", snippet(s)));
            }
        }
    }
}

// ---- dash array, style -----------------------------------------------------

pub(crate) fn parse_dasharray(s: &str) -> Result<Vec<f64>, String> {
    let t = trim(s);
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let v = parse_list(t, "stroke-dasharray", MAX_DASHES, scan_length)?;
    if v.iter().any(|&x| x < 0.0) {
        return Err(format!("stroke-dasharray \"{}\": negative value", snippet(s)));
    }
    let sum: f64 = v.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return Err(format!("stroke-dasharray \"{}\": sum must be positive and finite", snippet(s)));
    }
    Ok(v)
}

/// Splits `a:b;c:d` into declarations, honouring comments, quotes and
/// parentheses (so `;` inside `url(data:...;base64,...)` or `'a;b'` is kept).
fn split_declarations(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '/' if it.peek() == Some(&'*') => {
                it.next();
                let mut prev = '\0';
                for n in it.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            '\'' | '"' => {
                quote = Some(c);
                cur.push(c);
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                cur.push(c);
            }
            ';' if depth == 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

pub(crate) fn parse_style(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for decl in split_declarations(s) {
        let decl = trim(&decl);
        if decl.is_empty() {
            continue;
        }
        let Some((name, value)) = decl.split_once(':') else {
            return Err(format!("style declaration \"{}\" has no ':'", snippet(decl)));
        };
        let name = trim(name);
        if name.is_empty() {
            return Err(format!("style declaration \"{}\" has no property name", snippet(decl)));
        }
        let mut value = trim(value);
        if let Some(pos) = value.rfind('!').filter(|&pos| trim(&value[pos + 1..]).eq_ignore_ascii_case("important")) {
            value = trim(&value[..pos]);
        }
        out.push((name.to_ascii_lowercase(), value.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * (1.0 + b.abs())
    }

    fn rgb(s: &str) -> (f64, f64, f64) {
        match parse_paint(s).unwrap() {
            Paint::Rgb(r, g, b) => (r, g, b),
            p => panic!("{s}: {p:?}"),
        }
    }

    fn rgb255(s: &str) -> (u32, u32, u32) {
        let (r, g, b) = rgb(s);
        ((r * 255.0).round() as u32, (g * 255.0).round() as u32, (b * 255.0).round() as u32)
    }

    #[test]
    fn number_forms() {
        for (s, v) in [
            ("1", 1.0),
            ("-1", -1.0),
            ("+1", 1.0),
            (".5", 0.5),
            ("-.5e-2", -0.005),
            ("1e3", 1000.0),
            ("1E3", 1000.0),
            ("1.", 1.0),
            ("1.5", 1.5),
            (" 2 ", 2.0),
            ("\t\n3e+2\r", 300.0),
            ("1e-999", 0.0),
        ] {
            assert_eq!(parse_number(s).unwrap(), v, "{s}");
        }
    }

    #[test]
    fn number_rejects() {
        for s in [
            "", " ", ".", "-", "+", "e5", "1e", "1e+", "0x10", "inf", "-inf", "NaN", "nan", "Infinity", "1 2", "1,2",
            "1..2", "1.2.3", "--1", "1e999", "-1e999", "1px", "١", "1_0", "1e5.5",
        ] {
            assert!(parse_number(s).is_err(), "{s:?} should fail");
        }
        assert!(parse_number("1e999").unwrap_err().contains("out of range"));
    }

    #[test]
    fn number_error_names_input() {
        assert!(parse_number("abc").unwrap_err().contains("abc"));
        let long = "x".repeat(10_000);
        assert!(parse_number(&long).unwrap_err().len() < 200);
    }

    #[test]
    fn huge_digit_strings_are_fine() {
        let s = "9".repeat(5000);
        assert!(parse_number(&s).is_err()); // overflows to inf
        let s = format!("0.{}", "1".repeat(5000));
        assert!(close(parse_number(&s).unwrap(), 0.1111111111111111));
    }

    #[test]
    fn lengths_and_units() {
        assert_eq!(parse_length("10").unwrap(), 10.0);
        assert_eq!(parse_length("10px").unwrap(), 10.0);
        assert!(close(parse_length("3pt").unwrap(), 4.0));
        assert_eq!(parse_length("2pc").unwrap(), 32.0);
        assert_eq!(parse_length("1in").unwrap(), 96.0);
        assert!(close(parse_length("2.54cm").unwrap(), 96.0));
        assert!(close(parse_length(" 25.4mm ").unwrap(), 96.0));
        assert!(close(parse_length("1e1mm").unwrap(), 10.0 * 96.0 / 25.4));
        assert!(close(parse_length("-.5in").unwrap(), -48.0));
    }

    #[test]
    fn length_rejects() {
        for (s, word) in [("1em", "em"), ("1ex", "ex"), ("50%", "%"), ("1PX", "PX"), ("1e", "e"), ("1 px", "px")] {
            let e = parse_length(s).unwrap_err();
            assert!(e.contains(word) || e.contains("trailing"), "{s}: {e}");
        }
        assert!(parse_length("").is_err());
        assert!(parse_length("px").is_err());
        assert!(parse_length("1e308in").is_err());
        assert!(parse_length("1e999").is_err());
    }

    #[test]
    fn numbers_lists() {
        assert_eq!(parse_numbers("").unwrap(), Vec::<f64>::new());
        assert_eq!(parse_numbers("  \n ").unwrap(), Vec::<f64>::new());
        assert_eq!(parse_numbers("1,2 3 .5-.5").unwrap(), vec![1.0, 2.0, 3.0, 0.5, -0.5]);
        assert_eq!(parse_numbers("1.2.3").unwrap(), vec![1.2, 0.3]);
        assert_eq!(parse_numbers("1 , 2").unwrap(), vec![1.0, 2.0]);
        assert_eq!(parse_numbers("10-5").unwrap(), vec![10.0, -5.0]);
        assert_eq!(parse_numbers("1e2.5").unwrap(), vec![100.0, 0.5]);
        assert_eq!(parse_numbers("1e-2-3").unwrap(), vec![0.01, -3.0]);
    }

    #[test]
    fn numbers_list_rejects() {
        for s in [",1", "1,", "1,,2", "1 2,", "a", "1 a", "1 2 x3", "1e999", "1 inf"] {
            assert!(parse_numbers(s).is_err(), "{s:?}");
        }
        let e = parse_numbers("1 2 x").unwrap_err();
        assert!(e.contains("offset 4"), "{e}");
    }

    #[test]
    fn numbers_limit() {
        let ok = "1 ".repeat(1_000_000);
        assert_eq!(parse_numbers(&ok).unwrap().len(), 1_000_000);
        let bad = "1 ".repeat(1_000_001);
        assert!(parse_numbers(&bad).unwrap_err().contains("1000000"));
    }

    #[test]
    fn paint_basics() {
        assert_eq!(parse_paint("none").unwrap(), Paint::None);
        assert_eq!(parse_paint(" NONE ").unwrap(), Paint::None);
        assert_eq!(parse_paint("currentColor").unwrap(), Paint::CurrentColor);
        assert_eq!(parse_paint("currentcolor").unwrap(), Paint::CurrentColor);
        assert_eq!(rgb255("#f00"), (255, 0, 0));
        assert_eq!(rgb255("#FF8000"), (255, 128, 0));
        assert_eq!(rgb255("#abc"), (0xaa, 0xbb, 0xcc));
        assert_eq!(rgb("#000000"), (0.0, 0.0, 0.0));
        assert_eq!(rgb("#fff"), (1.0, 1.0, 1.0));
    }

    #[test]
    fn paint_rgb_function() {
        assert_eq!(rgb255("rgb(255,0,128)"), (255, 0, 128));
        assert_eq!(rgb255(" rgb( 10 , 20 , 30 ) "), (10, 20, 30));
        assert_eq!(rgb255("RGB(1,2,3)"), (1, 2, 3));
        assert_eq!(rgb("rgb(100%,0%,50%)"), (1.0, 0.0, 0.5));
        assert_eq!(rgb("rgb(300,-5,255)"), (1.0, 0.0, 1.0));
        assert_eq!(rgb("rgb(150%,-20%,0%)"), (1.0, 0.0, 0.0));
        assert_eq!(rgb("rgb(255, 50%, 0)"), (1.0, 0.5, 0.0));
    }

    #[test]
    fn paint_rejects() {
        for s in [
            "", "#", "#12", "#1234", "#12345", "#1234567", "#ggg", "#é12", "rgb(1,2)", "rgb(1,2,3,4)", "rgb(1,2,3",
            "rgb(a,b,c)", "rgb(,,)", "rgb(1e999,0,0)", "rgb(nan,0,0)", "redd", "rebeccapurple", "transparent",
            "hsl(0,0%,0%)", "rgba(1,2,3,0.5)", "red blue", "#12 3",
        ] {
            assert!(parse_paint(s).is_err(), "{s:?}");
        }
        assert!(parse_paint("transparent").unwrap_err().contains("transparent"));
    }

    #[test]
    fn paint_url_is_a_reference_to_this_file() {
        for (s, id) in [("url(#g)", "g"), ("URL(#g)", "g"), (" url( #g )", "g"), ("url('#a-b')", "a-b"), ("url(\"#x\")", "x")] {
            assert_eq!(parse_paint(s).unwrap(), Paint::Url(std::sync::Arc::from(id)), "{s}");
        }
        for s in ["url(file.svg#g)", "url(https://x/y#g)", "url(#)", "url()", "url(#a b)", "url(#a))", "url(\"#a')"] {
            let e = parse_paint(s).unwrap_err();
            assert!(e.contains("paint servers"), "{s}: {e}");
        }
        assert!(parse_paint("url(#g) red").unwrap_err().contains("fallback"));
    }

    #[test]
    fn color_table_has_147_entries() {
        assert_eq!(COLORS.len(), 147);
        let mut names: Vec<&str> = COLORS.iter().map(|c| c.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 147, "duplicate names");
        for (name, _) in COLORS {
            assert!(name.bytes().all(|c| c.is_ascii_lowercase()), "{name}");
            assert!(parse_paint(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn color_spot_values() {
        assert_eq!(rgb255("steelblue"), (70, 130, 180));
        assert_eq!(rgb255("aliceblue"), (240, 248, 255));
        assert_eq!(rgb255("yellowgreen"), (154, 205, 50));
        assert_eq!(rgb255("black"), (0, 0, 0));
        assert_eq!(rgb255("white"), (255, 255, 255));
        assert_eq!(rgb255("red"), (255, 0, 0));
        assert_eq!(rgb255("lime"), (0, 255, 0));
        assert_eq!(rgb255("green"), (0, 128, 0));
        assert_eq!(rgb255("navy"), (0, 0, 128));
        assert_eq!(rgb255("orange"), (255, 165, 0));
        assert_eq!(rgb255("lightgoldenrodyellow"), (250, 250, 210));
        assert_eq!(rgb255("mediumspringgreen"), (0, 250, 154));
        assert_eq!(rgb255("SteelBlue"), (70, 130, 180));
        assert_eq!(rgb255("  TOMATO "), (255, 99, 71));
    }

    #[test]
    fn color_grey_gray_pairs_agree() {
        for base in ["gray", "darkgray", "darkslategray", "dimgray", "lightgray", "lightslategray", "slategray"] {
            let grey = base.replace("gray", "grey");
            assert_eq!(parse_paint(base).unwrap(), parse_paint(&grey).unwrap(), "{base}");
        }
        assert_eq!(rgb255("gray"), (128, 128, 128));
        assert_eq!(rgb255("darkgray"), (169, 169, 169));
    }

    #[test]
    fn rebeccapurple_is_not_svg_1_1() {
        let e = parse_paint("rebeccapurple").unwrap_err();
        assert!(e.contains("rebeccapurple"), "{e}");
    }

    #[test]
    fn opacity() {
        assert_eq!(parse_opacity("0.5").unwrap(), 0.5);
        assert_eq!(parse_opacity("50%").unwrap(), 0.5);
        assert_eq!(parse_opacity("2").unwrap(), 1.0);
        assert_eq!(parse_opacity("-1").unwrap(), 0.0);
        assert_eq!(parse_opacity("150%").unwrap(), 1.0);
        assert_eq!(parse_opacity(" .25 ").unwrap(), 0.25);
        for s in ["", "%", "abc", "1e999", "nan", "0.5px"] {
            assert!(parse_opacity(s).is_err(), "{s:?}");
        }
    }

    fn mclose(m: Matrix, e: [f64; 6]) -> bool {
        close(m.a, e[0]) && close(m.b, e[1]) && close(m.c, e[2]) && close(m.d, e[3]) && close(m.e, e[4]) && close(m.f, e[5])
    }

    #[test]
    fn matrix_mul_order_and_apply() {
        let t = Matrix { e: 10.0, ..Matrix::IDENTITY };
        let s = Matrix { a: 2.0, d: 2.0, ..Matrix::IDENTITY };
        // t.mul(s): s first, then t.
        assert_eq!(t.mul(s).apply(1.0, 1.0), (12.0, 2.0));
        assert_eq!(s.mul(t).apply(1.0, 1.0), (22.0, 2.0));
        assert_eq!(Matrix::IDENTITY.mul(t), t);
        assert_eq!(t.mul(Matrix::IDENTITY), t);
    }

    #[test]
    fn transform_each_kind() {
        assert_eq!(parse_transform("").unwrap(), Matrix::IDENTITY);
        assert_eq!(parse_transform("   ").unwrap(), Matrix::IDENTITY);
        assert!(mclose(parse_transform("matrix(1 2 3 4 5 6)").unwrap(), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
        assert!(mclose(parse_transform("matrix(1,2,3,4,5,6)").unwrap(), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
        assert!(mclose(parse_transform("translate(5)").unwrap(), [1.0, 0.0, 0.0, 1.0, 5.0, 0.0]));
        assert!(mclose(parse_transform("translate(5, 6)").unwrap(), [1.0, 0.0, 0.0, 1.0, 5.0, 6.0]));
        assert!(mclose(parse_transform("scale(2)").unwrap(), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        assert!(mclose(parse_transform("scale(2 3)").unwrap(), [2.0, 0.0, 0.0, 3.0, 0.0, 0.0]));
        assert!(mclose(parse_transform("rotate(90)").unwrap(), [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]));
        assert!(mclose(parse_transform("skewX(45)").unwrap(), [1.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
        assert!(mclose(parse_transform("skewY(45)").unwrap(), [1.0, 1.0, 0.0, 1.0, 0.0, 0.0]));
    }

    #[test]
    fn rotate_exact_and_about_point() {
        let m = parse_transform("rotate(90)").unwrap();
        assert_eq!((m.a, m.b, m.c, m.d), (0.0, 1.0, -1.0, 0.0));
        let m = parse_transform("rotate(180)").unwrap();
        assert_eq!((m.a, m.b, m.c, m.d), (-1.0, 0.0, 0.0, -1.0));
        let m = parse_transform("rotate(-90)").unwrap();
        assert_eq!((m.a, m.b, m.c, m.d), (0.0, -1.0, 1.0, 0.0));
        // (1,0) -> (0,1) in SVG's y-down convention (positive angle clockwise on screen).
        assert_eq!(parse_transform("rotate(90)").unwrap().apply(1.0, 0.0), (0.0, 1.0));
        // Rotation about (10, 10): the centre is fixed.
        let m = parse_transform("rotate(37 10 10)").unwrap();
        let (x, y) = m.apply(10.0, 10.0);
        assert!(close(x, 10.0) && close(y, 10.0));
        let (x, y) = parse_transform("rotate(90 10 10)").unwrap().apply(20.0, 10.0);
        assert!(close(x, 10.0) && close(y, 20.0), "{x} {y}");
        let a = parse_transform("rotate(30 5 7)").unwrap();
        let b = parse_transform("translate(5 7) rotate(30) translate(-5 -7)").unwrap();
        assert!(mclose(a, [b.a, b.b, b.c, b.d, b.e, b.f]));
        let m = parse_transform("rotate(30)").unwrap();
        assert!(close(m.a, 30f64.to_radians().cos()) && close(m.b, 0.5));
    }

    #[test]
    fn transform_list_order() {
        // "A B" = A.mul(B): B applied to the point first.
        let m = parse_transform("translate(10 0) scale(2)").unwrap();
        assert_eq!(m.apply(1.0, 1.0), (12.0, 2.0));
        let m = parse_transform("scale(2), translate(10 0)").unwrap();
        assert_eq!(m.apply(1.0, 1.0), (22.0, 2.0));
        let m = parse_transform(" translate(1)translate(2)  ,translate(3) ").unwrap();
        assert_eq!(m.e, 6.0);
        let m = parse_transform("translate (1 2)").unwrap();
        assert_eq!((m.e, m.f), (1.0, 2.0));
    }

    #[test]
    fn transform_rejects() {
        for s in [
            "translate",
            "translate(",
            "translate()",
            "translate(1 2 3)",
            "scale(1 2 3)",
            "scale()",
            "rotate(1 2)",
            "rotate(1 2 3 4)",
            "skewX()",
            "skewX(1 2)",
            "skewY(1,2)",
            "matrix(1 2 3 4 5)",
            "matrix(1 2 3 4 5 6 7)",
            "shear(1)",
            "translate(a)",
            "translate(1,)",
            "translate(,1)",
            "translate(1)x",
            "translate(1),",
            ",translate(1)",
            "(1)",
            "translate(1))",
            "translate(1e999)",
            "scale(1e200) scale(1e200)",
            "Translate(1)",
            "translate(1)(2)",
            "1 2 3",
        ] {
            assert!(parse_transform(s).is_err(), "{s:?}");
        }
        assert!(parse_transform("shear(1)").unwrap_err().contains("shear"));
        assert!(parse_transform("rotate(1 2)").unwrap_err().contains("rotate"));
    }

    #[test]
    fn transform_results_are_finite() {
        let m = parse_transform("rotate(1e308)").unwrap();
        assert!(m.a.is_finite() && m.b.is_finite());
        let m = parse_transform("skewX(90)").unwrap();
        assert!(m.c.is_finite());
        assert!(parse_transform("scale(1e308) scale(10)").is_err());
        assert!(parse_transform("matrix(1e308 0 0 1e308 0 0) matrix(1e308 0 0 1e308 0 0)").is_err());
        assert!(parse_transform("translate(1e308) translate(1e308) scale(1e308) rotate(1 1e308 1e308)").is_err());
        assert!(parse_transform("rotate(45 1e308 1e308)").is_ok());
    }

    #[test]
    fn transform_limit_is_64() {
        let ok = "translate(1) ".repeat(64);
        assert_eq!(parse_transform(&ok).unwrap().e, 64.0);
        let bad = "translate(1) ".repeat(65);
        assert!(parse_transform(&bad).unwrap_err().contains("64"));
    }

    #[test]
    fn dasharray() {
        assert_eq!(parse_dasharray("none").unwrap(), Vec::<f64>::new());
        assert_eq!(parse_dasharray(" None ").unwrap(), Vec::<f64>::new());
        assert_eq!(parse_dasharray("").unwrap(), Vec::<f64>::new());
        assert_eq!(parse_dasharray("5,3").unwrap(), vec![5.0, 3.0]);
        assert_eq!(parse_dasharray("5 3 1").unwrap(), vec![5.0, 3.0, 1.0]);
        assert_eq!(parse_dasharray("0 4").unwrap(), vec![0.0, 4.0]);
        assert_eq!(parse_dasharray("1in 3pc").unwrap(), vec![96.0, 48.0]);
        assert_eq!(parse_dasharray("2px,1px").unwrap(), vec![2.0, 1.0]);
    }

    #[test]
    fn dasharray_rejects() {
        for s in ["0", "0 0", "-1 2", "1 -2", "a", "1,,2", "1,", "1em", "5%", "1e999", "1e308 1e308 1e308in", "nonex"] {
            assert!(parse_dasharray(s).is_err(), "{s:?}");
        }
        assert!(parse_dasharray("1em").unwrap_err().contains("em"));
    }

    #[test]
    fn dasharray_max_32() {
        let ok = "1 ".repeat(32);
        assert_eq!(parse_dasharray(&ok).unwrap().len(), 32);
        let bad = "1 ".repeat(33);
        assert!(parse_dasharray(&bad).unwrap_err().contains("32"));
        let huge = "1 ".repeat(1_000_000);
        assert!(parse_dasharray(&huge).is_err());
    }

    fn style(s: &str) -> Vec<(String, String)> {
        parse_style(s).unwrap()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn style_basics() {
        assert_eq!(style(""), vec![]);
        assert_eq!(style(" ; ;; "), vec![]);
        assert_eq!(style("fill:red"), vec![pair("fill", "red")]);
        assert_eq!(style("fill:red;"), vec![pair("fill", "red")]);
        assert_eq!(style(" Fill : red ; STROKE-width:2 "), vec![pair("fill", "red"), pair("stroke-width", "2")]);
        assert_eq!(style("a:b;c:d"), vec![pair("a", "b"), pair("c", "d")]);
        assert_eq!(style("a:b;a:c"), vec![pair("a", "b"), pair("a", "c")]);
        assert_eq!(style("fill:"), vec![pair("fill", "")]);
        assert_eq!(style("font-family: a:b"), vec![pair("font-family", "a:b")]);
    }

    #[test]
    fn style_comments_and_important() {
        assert_eq!(style("/* x */fill:red/* y */;/*z*/"), vec![pair("fill", "red")]);
        assert_eq!(style("fill:/* ; */red"), vec![pair("fill", "red")]);
        assert_eq!(style("/**/a:b;/*/ ; */c:d"), vec![pair("a", "b"), pair("c", "d")]);
        assert_eq!(style("fill:red !important"), vec![pair("fill", "red")]);
        assert_eq!(style("fill:red!IMPORTANT;stroke:blue ! important"), vec![pair("fill", "red"), pair("stroke", "blue")]);
        assert_eq!(style("fill:red!importantx"), vec![pair("fill", "red!importantx")]);
        // an unterminated comment swallows the rest
        assert_eq!(style("a:b;/* c:d"), vec![pair("a", "b")]);
    }

    #[test]
    fn style_quotes_and_parens_keep_semicolons() {
        assert_eq!(style("font-family:'a;b';fill:red"), vec![pair("font-family", "'a;b'"), pair("fill", "red")]);
        assert_eq!(style("fill:url(a;b);x:y"), vec![pair("fill", "url(a;b)"), pair("x", "y")]);
        assert_eq!(style("a:\"x\\\";y\";b:c"), vec![pair("a", "\"x\\\";y\""), pair("b", "c")]);
        assert_eq!(style("a:')'; b: c"), vec![pair("a", "')'"), pair("b", "c")]);
    }

    #[test]
    fn style_rejects() {
        for s in ["fill", "fill:red;stroke", ":red", " : ", "a:b;c"] {
            assert!(parse_style(s).is_err(), "{s:?}");
        }
        assert!(parse_style("fill red").unwrap_err().contains("fill red"));
    }

    #[test]
    fn hostile_inputs_never_panic() {
        let inputs = [
            "\u{0}", "é", "(((((", ")))))", "/*", "*/", "'", "\"", "\\", "rgb(", "rgb()", "url(", "#é", "translate(é)",
            "1\u{301}", "\u{feff}1", "💥", "e", "E5", "+e5", ".e5", "-.", "..", "1e+-1",
        ];
        for s in inputs {
            let _ = parse_number(s);
            let _ = parse_length(s);
            let _ = parse_numbers(s);
            let _ = parse_paint(s);
            let _ = parse_opacity(s);
            let _ = parse_transform(s);
            let _ = parse_dasharray(s);
            let _ = parse_style(s);
        }
        let long = "translate(1) rotate(".repeat(100_000);
        assert!(parse_transform(&long).is_err());
        let deep = "(".repeat(1_000_000);
        let _ = parse_style(&deep);
        let _ = parse_paint(&format!("rgb({})", ",".repeat(100_000)));
    }

    #[test]
    fn every_prefix_of_a_transform_is_handled() {
        let full = "matrix(1 2 3 4 5 6) rotate(30 1 2), skewX(5) scale(2,3)";
        for n in 0..=full.len() {
            let r = parse_transform(&full[..n]);
            if let Ok(m) = r {
                assert!(m.is_finite());
            }
        }
        assert!(parse_transform(full).is_ok());
    }
}
