//! The display list into content-stream operators (design section 5).
//!
//! A block is written as `open` (the box: `q`, the clip, the viewBox mapping with the y flip), then one
//! `q ... Q` group per item, then a closing `Q` from the caller. Every path is written in SVG user
//! coordinates; the first `cm` flips y once. Numbers have at most 4 decimals, trailing zeros trimmed (a matrix
//! entry keeps six significant digits, so a small scale survives), and were checked by `build` to be finite
//! and within +-32767, so nothing here can fail but the opacity callback and `put`. An item is handed to `put`
//! in chunks of about `CHUNK` bytes, so one item never buffers more than that however long its path is.

use super::build::{Doc, Fill, Geom, Gradient, Item, Shape, Stop, Stroke, OPAQUE};
use std::sync::Arc;
use super::path::Seg;
use super::value::Matrix;
use crate::{winansi_code, MAX_COORD};
use std::fmt::Write;

/// Bytes an item may hold in the buffer before it is handed to `put`. The buffer passes it by at most one
/// segment or one escaped character.
const CHUNK: usize = 64 << 10;

/// Appends `v` with at most `decimals` decimals and no trailing zeros (`-0` is `0`).
fn fixed(buf: &mut String, v: f64, decimals: usize) {
    let start = buf.len();
    let _ = write!(buf, "{v:.decimals$}");
    if buf[start..].contains('.') {
        while buf.ends_with('0') {
            buf.pop();
        }
        if buf.ends_with('.') {
            buf.pop();
        }
    }
    if &buf[start..] == "-0" {
        buf.truncate(start);
        buf.push('0');
    }
}

/// Appends `v` with at most 4 decimals and no trailing zeros (`-0` is `0`).
pub(crate) fn num(buf: &mut String, v: f64) {
    fixed(buf, v, 4);
}

/// Whether `num` writes `v` as `0` (a nonzero value below half of 0.0001 does).
pub(crate) fn writes_zero(v: f64) -> bool {
    let mut s = String::new();
    num(&mut s, v);
    s == "0"
}

/// Decimals of a matrix entry: six significant digits, but at least 4 (as every other number) and at most 12.
fn cm_decimals(v: f64) -> usize {
    if v == 0.0 {
        return 4;
    }
    (5 - v.abs().log10().floor() as i32).clamp(4, 12) as usize
}

/// `v` as `cm` writes it: rounded to `cm_decimals(v)` decimals. The text written is exactly this value.
pub(crate) fn cm_round(v: f64) -> f64 {
    let p = 10f64.powi(cm_decimals(v) as i32);
    (v * p).round() / p
}

/// Whether the matrix, written by `cm`, would be singular (its linear part rounds to a zero determinant), so
/// that a viewer cannot invert it. An exactly singular matrix is not drawn at all; this is the one that only
/// rounding makes singular.
pub(crate) fn cm_singular(m: &Matrix) -> bool {
    let [a, b, c, d] = [m.a, m.b, m.c, m.d].map(cm_round);
    a * d - b * c == 0.0
}

/// `a b c d e f cm` and a newline.
fn cm(buf: &mut String, m: &Matrix) {
    for (i, v) in [m.a, m.b, m.c, m.d, m.e, m.f].into_iter().enumerate() {
        if i > 0 {
            buf.push(' ');
        }
        fixed(buf, cm_round(v), cm_decimals(v));
    }
    buf.push_str(" cm\n");
}

/// `v` numbers separated by spaces, then `op` and a newline.
fn op(buf: &mut String, v: &[f64], name: &str) {
    for (i, &x) in v.iter().enumerate() {
        if i > 0 {
            buf.push(' ');
        }
        num(buf, x);
    }
    if !v.is_empty() {
        buf.push(' ');
    }
    buf.push_str(name);
    buf.push('\n');
}

/// An opacity in ten-thousandths as a PDF number (`5000` is `0.5`, `10000` is `1`).
pub(crate) fn opacity(v: u16) -> String {
    let mut s = String::new();
    num(&mut s, f64::from(v) / f64::from(OPAQUE));
    s
}

fn in_range(v: f64) -> bool {
    v.is_finite() && v.abs() <= f64::from(MAX_COORD)
}

/// The operators that open the box with its bottom-left corner at `(x, y)` and size `w` x `h` points:
///
/// ```text
/// q
/// x y w h re W n          the viewport clip, in page coordinates
/// a b c d e f cm          the viewBox mapping into the box (preserveAspectRatio) and the y flip
/// ```
///
/// The caller writes the items and a closing `Q`. Fails when the mapping needs a number outside +-32767
/// (a tiny `viewBox` scaled up a long way).
pub(crate) fn open(doc: &Doc, x: f64, y: f64, w: f64, h: f64) -> Result<(String, Matrix), String> {
    let [vx, vy, vw, vh] = doc.view_box;
    let (sx, sy) = (w / vw, h / vh);
    let (sx, sy, ox, oy) = match doc.align {
        None => (sx, sy, 0.0, 0.0),
        Some((ax, ay)) => {
            let s = if doc.slice { sx.max(sy) } else { sx.min(sy) };
            (s, s, (w - vw * s) * ax, (h - vh * s) * ay)
        }
    };
    // SVG's y axis points down from the top of the box: page y = (y + h) - oy - (Y - vy) * sy.
    let m = Matrix { a: sx, b: 0.0, c: 0.0, d: -sy, e: x + ox - vx * sx, f: y + h - oy + vy * sy };
    let all = [x, y, w, h, m.a, m.d, m.e, m.f];
    if !all.iter().all(|&v| in_range(v)) {
        return Err(format!(
            "the viewBox mapping needs a coordinate out of range (more than {MAX_COORD} in magnitude): the box is {w} x {h} pt for a viewBox of {vw} x {vh}"
        ));
    }
    if cm_singular(&m) {
        return Err(format!(
            "the viewBox mapping collapses a side to zero when written: the box is {w} x {h} pt for a viewBox of {vw} x {vh}"
        ));
    }
    let mut s = String::with_capacity(160);
    s.push_str("q\n");
    op(&mut s, &[x, y, w, h], "re W n");
    cm(&mut s, &m);
    Ok((s, m))
}

/// Hands `buf` to `put` and empties it once it holds a chunk.
fn flush<E>(buf: &mut String, put: &mut impl FnMut(&str) -> Result<(), E>) -> Result<(), E> {
    if buf.len() >= CHUNK {
        put(buf)?;
        buf.clear();
    }
    Ok(())
}

fn path<E>(buf: &mut String, segs: &[Seg], put: &mut impl FnMut(&str) -> Result<(), E>) -> Result<(), E> {
    for s in segs {
        match *s {
            Seg::Move(x, y) => op(buf, &[x, y], "m"),
            Seg::Line(x, y) => op(buf, &[x, y], "l"),
            Seg::Cubic(a, b, c, d, e, f) => op(buf, &[a, b, c, d, e, f], "c"),
            Seg::Close => op(buf, &[], "h"),
        }
        flush(buf, put)?;
    }
    Ok(())
}

/// A WinAnsi string literal, escaped as the body text is.
fn literal<E>(buf: &mut String, text: &str, put: &mut impl FnMut(&str) -> Result<(), E>) -> Result<(), E> {
    buf.push('(');
    for c in text.chars() {
        match winansi_code(c) {
            b @ (b'(' | b')' | b'\\') => {
                buf.push('\\');
                buf.push(char::from(b));
            }
            b @ 0x80..=0xFF => {
                let _ = write!(buf, "\\{b:03o}");
            }
            b => buf.push(char::from(b)),
        }
        flush(buf, put)?;
    }
    buf.push(')');
    Ok(())
}

fn stroke_state(buf: &mut String, s: &Stroke) {
    // Only what differs from the PDF defaults: width 1, butt caps, miter joins, miter limit 10, solid.
    if s.width != 1.0 {
        op(buf, &[s.width], "w");
    }
    if s.cap != 0 {
        op(buf, &[f64::from(s.cap)], "J");
    }
    if s.join != 0 {
        op(buf, &[f64::from(s.join)], "j");
    }
    if s.miter != 10.0 {
        op(buf, &[s.miter], "M");
    }
    if !s.dash.is_empty() {
        buf.push('[');
        for (i, &d) in s.dash.iter().enumerate() {
            if i > 0 {
                buf.push(' ');
            }
            num(buf, d);
        }
        buf.push_str("] ");
        op(buf, &[s.dash_offset], "d");
    }
}

/// A number of a pattern dictionary: the six significant digits of a matrix entry, and at least 4 decimals.
fn gnum(buf: &mut String, v: f64) {
    fixed(buf, cm_round(v), cm_decimals(v));
}

fn colour(buf: &mut String, c: &[f64; 3]) {
    buf.push('[');
    for (i, &v) in c.iter().enumerate() {
        if i > 0 {
            buf.push(' ');
        }
        num(buf, v);
    }
    buf.push(']');
}

/// The PDF function of the stops: one exponential interpolation for two stops, else a stitching function.
fn function(buf: &mut String, stops: &[Stop]) {
    let piece = |buf: &mut String, a: &Stop, b: &Stop| {
        buf.push_str("<< /FunctionType 2 /Domain [0 1] /C0 ");
        colour(buf, &a.rgb);
        buf.push_str(" /C1 ");
        colour(buf, &b.rgb);
        buf.push_str(" /N 1 >>");
    };
    if let [a, b] = stops {
        piece(buf, a, b);
        return;
    }
    buf.push_str("<< /FunctionType 3 /Domain [0 1] /Functions [");
    for (i, w) in stops.windows(2).enumerate() {
        if i > 0 {
            buf.push(' ');
        }
        piece(buf, &w[0], &w[1]);
    }
    buf.push_str("] /Bounds [");
    for (i, s) in stops[1..stops.len() - 1].iter().enumerate() {
        if i > 0 {
            buf.push(' ');
        }
        fixed(buf, s.offset, 6);
    }
    buf.push_str("] /Encode [");
    for i in 0..stops.len() - 1 {
        buf.push_str(if i > 0 { " 0 1" } else { "0 1" });
    }
    buf.push_str("] >>");
}

/// A pattern matrix as the PDF array text.
fn matrix_text(m: &Matrix) -> String {
    let mut s = String::with_capacity(48);
    s.push('[');
    for (i, v) in [m.a, m.b, m.c, m.d, m.e, m.f].into_iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        gnum(&mut s, v);
    }
    s.push(']');
    s
}

/// The pattern dictionary of a gradient painted with `matrix` (the array text of the matrix from the gradient's
/// space to the page). The shading and its function are inline, so one pattern is one object.
pub(crate) fn pattern_dict(g: &Gradient, matrix: &str) -> String {
    let mut s = String::with_capacity(256 + 80 * g.stops.len());
    let (kind, coords): (u8, Vec<f64>) = match g.geom {
        Geom::Linear { x1, y1, x2, y2 } => (2, vec![x1, y1, x2, y2]),
        Geom::Radial { cx, cy, r, fx, fy } => (3, vec![fx, fy, 0.0, cx, cy, r]),
    };
    let _ = write!(s, "<< /Type /Pattern /PatternType 2 /Matrix {matrix} /Shading << /ShadingType {kind} /ColorSpace /DeviceRGB /Coords [");
    for (i, v) in coords.into_iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        gnum(&mut s, v);
    }
    s.push_str("] /Function ");
    function(&mut s, &g.stops);
    s.push_str(" /Extend [true true] >> >>");
    s
}

/// Writes one item as a `q ... Q` group into `buf`, handing the buffer to `put` each time it holds a chunk
/// (the caller hands over what is left), so a long path never sits in memory whole and the content cap is
/// checked as it is written. `gs` maps a (fill, stroke) opacity pair to the number of its `ExtGState` minus
/// one; it is called only for an item with an opacity below 1. Their errors are the only ones this returns.
pub(crate) fn item<E>(
    item: &Item,
    boxm: &Matrix,
    buf: &mut String,
    gs: &mut impl FnMut(u16, u16) -> Result<usize, E>,
    pat: &mut impl FnMut(&Arc<Gradient>, &str) -> Result<usize, E>,
    put: &mut impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    buf.push_str("q\n");
    // Clips are written in the root user space, before the item's own transform.
    for c in &item.clips {
        path(buf, &c.segs, put)?;
        buf.push_str(if c.even_odd { "W* n\n" } else { "W n\n" });
    }
    let m = &item.matrix;
    if *m != Matrix::IDENTITY {
        cm(buf, m);
    }
    // A gradient is a pattern whose matrix maps to the page, so it is the box mapping, the item's matrix and the
    // gradient's own matrix. A product that is written as a point cannot be inverted: the paint is the last stop's
    // colour, which is what pad shows beyond a point.
    let mut paint = |buf: &mut String, f: &Fill, stroke: bool| -> Result<(), E> {
        match f {
            Fill::Rgb(c) => op(buf, c, if stroke { "RG" } else { "rg" }),
            Fill::Gradient(g, local) => {
                let m = boxm.mul(item.matrix).mul(**local);
                if cm_singular(&m) {
                    op(buf, &g.stops[g.stops.len() - 1].rgb, if stroke { "RG" } else { "rg" });
                } else {
                    let n = pat(g, &matrix_text(&m))?;
                    let _ = writeln!(buf, "/Pattern {}\n/P{} {}", if stroke { "CS" } else { "cs" }, n + 1, if stroke { "SCN" } else { "scn" });
                }
            }
        }
        Ok(())
    };
    if let Some(f) = &item.fill {
        paint(buf, f, false)?;
    }
    if let Some(s) = &item.stroke {
        paint(buf, &s.paint, true)?;
        stroke_state(buf, s);
    }
    if item.fill_op != OPAQUE || item.stroke_op != OPAQUE {
        let n = gs(item.fill_op, item.stroke_op)?;
        let _ = writeln!(buf, "/GS{} gs", n + 1);
    }
    match &item.shape {
        Shape::Text { font, size, x, y, text } => {
            // Under the y flip text would be mirrored, so the text matrix flips it back.
            let _ = write!(buf, "BT /F{} ", font.index() + 1);
            num(buf, *size);
            buf.push_str(" Tf 1 0 0 -1 ");
            num(buf, *x);
            buf.push(' ');
            num(buf, *y);
            buf.push_str(" Tm ");
            literal(buf, text, put)?;
            buf.push_str(" Tj ET\n");
        }
        Shape::Path(segs) => {
            let fill_op = if item.even_odd { "f*" } else { "f" };
            match (item.fill.is_some(), &item.stroke) {
                (true, Some(_)) if item.fill_op == OPAQUE && item.stroke_op == OPAQUE => {
                    path(buf, segs, put)?;
                    buf.push_str(if item.even_odd { "B*\n" } else { "B\n" });
                }
                // With transparency `B` is a knockout group, which is not what SVG draws: paint the stroke
                // over the fill as a second operation instead.
                (true, Some(_)) => {
                    path(buf, segs, put)?;
                    buf.push_str(fill_op);
                    buf.push('\n');
                    path(buf, segs, put)?;
                    buf.push_str("S\n");
                }
                (true, None) => {
                    path(buf, segs, put)?;
                    buf.push_str(fill_op);
                    buf.push('\n');
                }
                (false, Some(_)) => {
                    path(buf, segs, put)?;
                    buf.push_str("S\n");
                }
                (false, None) => {}
            }
        }
    }
    buf.push_str("Q\n");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::Svg;
    use std::convert::Infallible;

    fn n(v: f64) -> String {
        let mut s = String::new();
        num(&mut s, v);
        s
    }

    #[test]
    fn number_formatting() {
        assert_eq!(n(0.0), "0");
        assert_eq!(n(-0.0), "0");
        assert_eq!(n(1.0), "1");
        assert_eq!(n(-1.0), "-1");
        assert_eq!(n(0.5), "0.5");
        assert_eq!(n(0.25), "0.25");
        assert_eq!(n(1.0 / 3.0), "0.3333");
        assert_eq!(n(2.0 / 3.0), "0.6667");
        assert_eq!(n(-0.00004), "0");
        assert_eq!(n(-0.00006), "-0.0001");
        assert_eq!(n(0.00004), "0");
        assert_eq!(n(100.0), "100");
        assert_eq!(n(32767.0), "32767");
        assert_eq!(n(-32767.0), "-32767");
        assert_eq!(n(10.50), "10.5");
        assert_eq!(n(1230.0), "1230");
        assert_eq!(n(0.1 + 0.2), "0.3");
        assert_eq!(n(123.456_789), "123.4568");
        // No exponent form for tiny or large finite values.
        assert!(!n(1e-30).contains('e') && !n(1e30).contains('e'));
        assert_eq!(opacity(10_000), "1");
        assert_eq!(opacity(5000), "0.5");
        assert_eq!(opacity(3333), "0.3333");
        assert_eq!(opacity(1), "0.0001");
        assert_eq!(opacity(0), "0");
    }

    #[test]
    fn matrix_entries_keep_six_significant_digits() {
        let m = |a: f64, d: f64| {
            let mut s = String::new();
            cm(&mut s, &Matrix { a, d, e: 12.34567, f: -0.00004, ..Matrix::IDENTITY });
            s
        };
        assert_eq!(m(0.00001, 0.00033), "0.00001 0 0 0.00033 12.3457 -0.00004 cm\n");
        assert_eq!(m(1.0 / 3.0, 2.0), "0.333333 0 0 2 12.3457 -0.00004 cm\n");
        assert_eq!(m(-0.000_123_456_7, 1.0), "-0.000123457 0 0 1 12.3457 -0.00004 cm\n");
        assert!(!m(1e-12, 1.0).contains('e'));
        let mat = |a: f64, b: f64, c: f64, d: f64| Matrix { a, b, c, d, e: 0.0, f: 0.0 };
        assert!(!cm_singular(&mat(0.00001, 0.0, 0.0, 0.00001)));
        assert!(cm_singular(&mat(1e-14, 0.0, 0.0, 1.0)));
        // Singular only because rounding makes the two columns equal.
        assert!(cm_singular(&mat(1.0, 1.0, 1.0, 1.000_000_1)));
        assert!(!cm_singular(&mat(1.0, 1.0, 1.0, 1.001)));
    }

    #[test]
    fn writes_zero_agrees_with_num() {
        assert!(writes_zero(0.0) && writes_zero(-0.0) && writes_zero(0.00001) && writes_zero(-0.00004));
        assert!(!writes_zero(0.0001) && !writes_zero(0.00006) && !writes_zero(-1.0));
    }

    #[test]
    fn a_long_path_is_handed_over_in_chunks() {
        let d = "L1 2 ".repeat(60_000);
        let svg = doc_of(&format!(r#"<svg viewBox="0 0 10 10"><path d="M0 0 {d}" stroke="red" fill-opacity="0.5"/></svg>"#));
        let (mut sizes, mut total) = (Vec::new(), 0);
        let mut buf = String::new();
        svg.emit::<Infallible>(&Matrix::IDENTITY, &mut buf, &mut |_, _| Ok(0), &mut |_| Ok(0), |s| {
            sizes.push(s.len());
            total += s.len();
            Ok(())
        })
        .unwrap();
        // The path is written twice (fill, then stroke): about 700 KB in all, in pieces of a chunk.
        assert!(total > 600_000 && sizes.len() > 10, "{total} bytes in {} pieces", sizes.len());
        assert!(sizes.iter().all(|&n| n < CHUNK + 256), "{:?}", sizes.iter().max());
    }

    fn doc_of(s: &str) -> Svg {
        Svg::parse(s.as_bytes()).unwrap()
    }

    fn open_of(svg: &str, x: f64, y: f64, w: f64, h: f64) -> Vec<String> {
        doc_of(svg).open(x, y, w, h).unwrap().0.lines().map(String::from).collect()
    }

    #[test]
    fn open_maps_the_view_box_and_flips_y() {
        // viewBox the same shape as the box: scale 2, y flipped about the top of the box.
        let l = open_of(r#"<svg viewBox="0 0 100 50"/>"#, 50.0, 100.0, 200.0, 100.0);
        assert_eq!(l, ["q", "50 100 200 100 re W n", "2 0 0 -2 50 200 cm"]);
        // A viewBox origin moves the content: user (10, 20) lands on the box's top-left corner.
        let l = open_of(r#"<svg viewBox="10 20 100 50"/>"#, 0.0, 0.0, 100.0, 50.0);
        assert_eq!(l[2], "1 0 0 -1 -10 70 cm");
    }

    #[test]
    fn open_preserve_aspect_ratio() {
        let cm = |par: &str| {
            let l = open_of(&format!(r#"<svg viewBox="0 0 100 50" preserveAspectRatio="{par}"/>"#), 0.0, 0.0, 100.0, 100.0);
            l[2].clone()
        };
        // The box is square, the viewBox twice as wide as tall: meet fits the width (scale 1).
        assert_eq!(cm("xMidYMid"), "1 0 0 -1 0 75 cm");
        assert_eq!(cm("xMinYMin"), "1 0 0 -1 0 100 cm");
        assert_eq!(cm("xMaxYMax"), "1 0 0 -1 0 50 cm");
        assert_eq!(cm("xMidYMid meet"), "1 0 0 -1 0 75 cm");
        // Slice fits the height (scale 2) and crops the sides; the clip stays the box.
        assert_eq!(cm("xMidYMid slice"), "2 0 0 -2 -50 100 cm");
        assert_eq!(cm("xMinYMid slice"), "2 0 0 -2 0 100 cm");
        assert_eq!(cm("xMaxYMid slice"), "2 0 0 -2 -100 100 cm");
        // `none` stretches each axis.
        assert_eq!(cm("none"), "1 0 0 -2 0 100 cm");
        let l = open_of(r#"<svg viewBox="0 0 100 50" preserveAspectRatio="xMidYMid slice"/>"#, 10.0, 20.0, 100.0, 100.0);
        assert_eq!(l[1], "10 20 100 100 re W n");
    }

    #[test]
    fn open_rejects_a_mapping_out_of_range() {
        let svg = doc_of(r#"<svg viewBox="0 0 0.001 0.001"/>"#);
        let e = svg.open(50.0, 50.0, 400.0, 400.0).unwrap_err();
        assert!(e.contains("out of range") && e.contains("viewBox"), "{e}");
        assert!(doc_of(r#"<svg viewBox="0 0 1 1"/>"#).open(50.0, 50.0, 400.0, 400.0).is_ok());
    }

    /// The output, the opacity pairs and the pattern dictionaries of an emission with the identity box matrix.
    fn emit_full(svg: &str) -> (String, Vec<(u16, u16)>, Vec<String>) {
        let svg = doc_of(svg);
        let mut out = String::new();
        let mut pairs: Vec<(u16, u16)> = Vec::new();
        let mut pats: Vec<String> = Vec::new();
        let mut buf = String::new();
        svg.emit::<Infallible>(
            &Matrix::IDENTITY,
            &mut buf,
            &mut |f, s| {
                Ok(pairs.iter().position(|p| *p == (f, s)).unwrap_or_else(|| {
                    pairs.push((f, s));
                    pairs.len() - 1
                }))
            },
            &mut |b| {
                Ok(pats.iter().position(|p| p == b).unwrap_or_else(|| {
                    pats.push(b.to_string());
                    pats.len() - 1
                }))
            },
            |s| {
                out.push_str(s);
                Ok(())
            },
        )
        .unwrap();
        (out, pairs, pats)
    }

    fn emit_all(svg: &str) -> (String, Vec<(u16, u16)>) {
        let (out, pairs, _) = emit_full(svg);
        (out, pairs)
    }

    fn body(svg_body: &str) -> String {
        emit_all(&format!(r#"<svg viewBox="0 0 100 100">{svg_body}</svg>"#)).0
    }

    #[test]
    fn a_filled_rect_writes_only_what_differs() {
        assert_eq!(
            body(r#"<rect x="1" y="2" width="10" height="20" fill="red"/>"#),
            "q\n1 0 0 rg\n1 2 m\n11 2 l\n11 22 l\n1 22 l\nh\nf\nQ\n"
        );
        // Default black fill and no stroke: no stroke state at all.
        assert_eq!(body(r#"<path d="M0 0L5 5Z"/>"#), "q\n0 0 0 rg\n0 0 m\n5 5 l\nh\nf\nQ\n");
    }

    #[test]
    fn a_clip_is_written_in_the_root_space_before_the_items_own_matrix() {
        let b = body(
            r#"<clipPath id="c"><rect x="10" y="10" width="20" height="20"/></clipPath>
            <g transform="translate(5 0)" clip-path="url(#c)"><rect width="50" height="50" fill="red" transform="translate(1 0)"/></g>"#,
        );
        let clip = "q\n15 10 m\n35 10 l\n35 30 l\n15 30 l\nh\nW n\n";
        assert!(b.starts_with(clip), "{b}");
        // Then the item's own transform, so the clip is not moved by it.
        let rest = &b[clip.len()..];
        assert!(rest.starts_with("1 0 0 1 6 0 cm\n"), "{b}");
        // Two clips: outermost first, and the rule picks the operator.
        let b = body(
            r#"<clipPath id="a"><rect width="9" height="9"/></clipPath><clipPath id="b" clip-rule="evenodd"><rect width="7" height="7"/></clipPath>
            <g clip-path="url(#a)"><rect width="5" height="5" clip-path="url(#b)"/></g>"#,
        );
        let (first, second) = (b.find("W n\n").unwrap(), b.find("W* n\n").unwrap());
        assert!(first < second && b.matches(" n\n").count() == 2, "{b}");
    }

    #[test]
    fn stroke_state_writes_only_non_defaults() {
        let b = body(r##"<path d="M0 0L5 5" fill="none" stroke="#0000ff"/>"##);
        // SVG's default miter limit is 4, PDF's is 10, so it is written; width 1, butt cap, miter join are not.
        assert_eq!(b, "q\n0 0 1 RG\n4 M\n0 0 m\n5 5 l\nS\nQ\n");
        let b = body(
            r#"<path d="M0 0L5 5" fill="none" stroke="red" stroke-width="3" stroke-linecap="round" stroke-linejoin="bevel"
                stroke-miterlimit="10" stroke-dasharray="3 2" stroke-dashoffset="1.5"/>"#,
        );
        assert_eq!(b, "q\n1 0 0 RG\n3 w\n1 J\n2 j\n[3 2] 1.5 d\n0 0 m\n5 5 l\nS\nQ\n");
        let b = body(r#"<path d="M0 0L5 5" fill="none" stroke="red" stroke-linecap="square" stroke-dasharray="4"/>"#);
        assert!(b.contains("2 J\n") && b.contains("[4 4] 0 d\n"), "{b}");
    }

    #[test]
    fn paint_operators_follow_fill_stroke_and_rule() {
        let p = |attrs: &str| {
            let b = body(&format!(r#"<path d="M0 0L5 5L0 5" {attrs}/>"#));
            b.lines().rev().nth(1).unwrap().to_string()
        };
        assert_eq!(p(""), "f");
        assert_eq!(p(r#"fill-rule="evenodd""#), "f*");
        assert_eq!(p(r#"fill="none" stroke="red""#), "S");
        assert_eq!(p(r#"stroke="red""#), "B");
        assert_eq!(p(r#"stroke="red" fill-rule="evenodd""#), "B*");
        assert_eq!(body(r#"<path d="M0 0L5 5" fill="none"/>"#), "");
    }

    #[test]
    fn a_non_identity_matrix_is_written_once() {
        let b = body(r#"<g transform="translate(5 6)"><rect width="1" height="1" transform="scale(2)"/></g>"#);
        assert!(b.starts_with("q\n2 0 0 2 5 6 cm\n0 0 0 rg\n"), "{b}");
        assert_eq!(b.matches("cm").count(), 1);
        assert!(!body(r#"<rect width="1" height="1"/>"#).contains("cm"));
    }

    #[test]
    fn an_opacity_pair_calls_back_and_names_the_state() {
        let (b, pairs) = emit_all(
            r#"<svg viewBox="0 0 100 100"><rect width="1" height="1" fill-opacity="0.5"/>
               <rect width="2" height="2" fill-opacity="0.5"/><rect width="2" height="2" fill="none" stroke="red" stroke-opacity="0.25"/></svg>"#,
        );
        assert_eq!(pairs, [(5000, 10_000), (10_000, 2500)]);
        assert_eq!(b.matches("/GS1 gs\n").count(), 2);
        assert_eq!(b.matches("/GS2 gs\n").count(), 1);
        // No callback for an opaque item.
        assert!(emit_all(r#"<svg viewBox="0 0 1 1"><rect width="1" height="1"/></svg>"#).1.is_empty());
    }

    #[test]
    fn fill_and_stroke_with_transparency_are_painted_separately() {
        let b = body(r#"<path d="M0 0L5 5L0 5" stroke="red" fill-opacity="0.5"/>"#);
        assert!(!b.contains("\nB\n"));
        assert_eq!(b.matches("\nf\n").count(), 1);
        assert_eq!(b.matches("\nS\n").count(), 1);
        assert_eq!(b.matches(" l\n").count(), 4); // the path twice
        assert_eq!(b.matches("0 0 m\n").count(), 2);
        // The gs comes before the first path.
        assert!(b.find("gs").unwrap() < b.find(" m").unwrap());
    }

    #[test]
    fn the_callback_error_stops_the_emission() {
        let svg = doc_of(r#"<svg viewBox="0 0 1 1"><rect width="1" height="1" fill-opacity="0.5"/></svg>"#);
        let mut buf = String::new();
        let mut puts = 0;
        let r = svg.emit(&Matrix::IDENTITY, &mut buf, &mut |_, _| Err::<usize, &str>("too many"), &mut |_| Ok(0), |_| {
            puts += 1;
            Ok(())
        });
        assert_eq!(r, Err("too many"));
        assert_eq!(puts, 0);
    }

    #[test]
    fn text_is_written_with_a_flipped_matrix() {
        let b = body(r#"<text x="10" y="20" font-size="12" fill="blue">Hi (a) \ \u{e9}</text>"#.replace("\\u{e9}", "\u{e9}").as_str());
        assert_eq!(b, "q\n0 0 1 rg\nBT /F1 12 Tf 1 0 0 -1 10 20 Tm (Hi \\(a\\) \\\\ \\351) Tj ET\nQ\n");
        let b = body(r#"<text font-family="Courier" font-weight="bold" font-size="9">A</text>"#);
        assert!(b.contains("BT /F4 9 Tf 1 0 0 -1 0 0 Tm (A) Tj ET"), "{b}");
        // Characters outside WinAnsi are written as `?`, as in body text.
        let b = body("<text>\u{4e2d}\u{2603}</text>");
        assert!(b.contains("(??)"), "{b}");
        // Opacity on text uses the fill value.
        let b = body(r#"<text fill-opacity="0.5">A</text>"#);
        assert!(b.contains("/GS1 gs\nBT"), "{b}");
    }

    #[test]
    fn circles_are_four_cubics() {
        let b = body(r#"<circle cx="50" cy="50" r="10" fill="none" stroke="black"/>"#);
        assert_eq!(b.matches(" c\n").count(), 4);
        assert!(b.contains("60 50 m\n"));
        assert!(b.contains("50 60 "), "{b}");
    }

    const LG: &str = r##"<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="#00f"/></linearGradient>"##;

    #[test]
    fn a_linear_gradient_is_one_pattern_with_an_inline_shading() {
        let (out, _, pats) = emit_full(&format!(r#"<svg viewBox="0 0 100 100">{LG}<rect x="10" y="20" width="40" height="10" fill="url(#g)"/></svg>"#));
        assert_eq!(out, "q\n/Pattern cs\n/P1 scn\n10 20 m\n50 20 l\n50 30 l\n10 30 l\nh\nf\nQ\n");
        assert_eq!(
            pats,
            ["<< /Type /Pattern /PatternType 2 /Matrix [40 0 0 10 10 20] /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> /Extend [true true] >> >>"]
        );
    }

    #[test]
    fn a_radial_gradient_starts_at_its_focal_point() {
        let (_, _, pats) = emit_full(
            r##"<svg viewBox="0 0 100 100"><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="50" cy="40" r="30" fx="45" fy="35"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient><circle cx="50" cy="40" r="30" fill="url(#g)"/></svg>"##,
        );
        assert_eq!(pats.len(), 1);
        assert!(pats[0].contains("/ShadingType 3") && pats[0].contains("/Coords [45 35 0 50 40 30]"), "{}", pats[0]);
        assert!(pats[0].contains("/Matrix [1 0 0 1 0 0]"), "{}", pats[0]);
    }

    #[test]
    fn three_stops_are_a_stitching_function() {
        let (_, _, pats) = emit_full(
            r##"<svg viewBox="0 0 100 100"><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="0.25" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="9" height="9" fill="url(#g)"/></svg>"##,
        );
        assert!(
            pats[0].contains(
                "/Function << /FunctionType 3 /Domain [0 1] /Functions [<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 1 0] /N 1 >> << /FunctionType 2 /Domain [0 1] /C0 [0 1 0] /C1 [0 0 1] /N 1 >>] /Bounds [0.25] /Encode [0 1 0 1] >>"
            ),
            "{}",
            pats[0]
        );
    }

    #[test]
    fn a_stroke_gradient_uses_the_stroking_operators_and_equal_patterns_are_shared() {
        let (out, _, pats) = emit_full(&format!(r#"<svg viewBox="0 0 100 100">{LG}<rect width="9" height="9" fill="url(#g)" stroke="url(#g)"/></svg>"#));
        assert_eq!(pats.len(), 1);
        assert!(out.starts_with("q\n/Pattern cs\n/P1 scn\n/Pattern CS\n/P1 SCN\n"), "{out}");
        assert!(out.ends_with("h\nB\nQ\n"), "{out}");
        // Two shapes with different boxes need two patterns.
        let (_, _, pats) = emit_full(&format!(r#"<svg viewBox="0 0 100 100">{LG}<rect width="9" height="9" fill="url(#g)"/><rect width="8" height="9" fill="url(#g)"/></svg>"#));
        assert_eq!(pats.len(), 2);
    }

    #[test]
    fn the_pattern_matrix_is_the_box_item_and_gradient_matrices_in_order() {
        let svg = doc_of(&format!(r#"<svg viewBox="0 0 100 100">{LG}<g transform="translate(3 4)"><rect x="10" y="20" width="40" height="10" fill="url(#g)"/></g></svg>"#));
        let mut pats: Vec<String> = Vec::new();
        let mut buf = String::new();
        let boxm = Matrix { a: 2.0, b: 0.0, c: 0.0, d: -2.0, e: 5.0, f: 100.0 };
        svg.emit::<Infallible>(
            &boxm,
            &mut buf,
            &mut |_, _| Ok(0),
            &mut |b| {
                pats.push(b.to_string());
                Ok(0)
            },
            |_| Ok(()),
        )
        .unwrap();
        // x: 2 * (40 x + 10 + 3) + 5 = 80 x + 31; y: -2 * (10 y + 20 + 4) + 100 = -20 y + 52.
        assert!(pats[0].contains("/Matrix [80 0 0 -20 31 52]"), "{}", pats[0]);
    }

    #[test]
    fn an_opaque_document_without_gradients_asks_for_no_pattern() {
        let (_, pairs, pats) = emit_full(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red" fill-opacity="0.5"/></svg>"#);
        assert!(pats.is_empty());
        assert_eq!(pairs.len(), 1);
    }
}
