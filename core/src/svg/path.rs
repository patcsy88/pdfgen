//! SVG path data (`d` attribute) to absolute move/line/cubic/close segments.
//!
//! Follows the SVG 1.1 path grammar (implicit repeats, optional separators,
//! arc flags without separators) and the arc conversion of appendix F.6.

use super::value::{scan_number, sin_cos_deg, skip_ws};
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// What the previous command left for `S`/`T` reflection.
#[derive(Clone, Copy)]
enum Prev {
    None,
    Cubic(f64, f64),
    Quad(f64, f64),
}

struct Parser<'a> {
    b: &'a [u8],
    d: &'a str,
    pos: usize,
    cmd: u8,
    max: usize,
    segs: Vec<Seg>,
    cx: f64,
    cy: f64,
    sx: f64,
    sy: f64,
    /// A `Z` closed the subpath: the next drawing command starts a new one.
    need_move: bool,
    prev: Prev,
}

/// Parses path data into absolute segments. At most `max_segs` segments.
pub(crate) fn parse(d: &str, max_segs: usize) -> Result<Vec<Seg>, String> {
    let mut p = Parser {
        b: d.as_bytes(),
        d,
        pos: 0,
        cmd: 0,
        max: max_segs,
        segs: Vec::new(),
        cx: 0.0,
        cy: 0.0,
        sx: 0.0,
        sy: 0.0,
        need_move: false,
        prev: Prev::None,
    };
    p.run()?;
    Ok(p.segs)
}

impl Parser<'_> {
    fn err(&self, msg: &str) -> String {
        if self.cmd == 0 {
            format!("path data: offset {}: {msg}", self.pos)
        } else {
            format!("path data: offset {}, command '{}': {msg}", self.pos, char::from(self.cmd))
        }
    }

    fn run(&mut self) -> Result<(), String> {
        self.pos = skip_ws(self.b, 0);
        if self.pos >= self.b.len() {
            return Ok(());
        }
        if !matches!(self.b[self.pos], b'M' | b'm') {
            return Err(self.err("path data must start with M or m"));
        }
        loop {
            self.pos = skip_ws(self.b, self.pos);
            let Some(&c) = self.b.get(self.pos) else {
                return Ok(());
            };
            if !b"MmLlHhVvCcSsQqTtAaZz".contains(&c) {
                self.cmd = 0;
                let shown = self.d.get(self.pos..).and_then(|r| r.chars().next()).unwrap_or('?');
                return Err(self.err(&format!("expected a command, found {shown:?}")));
            }
            self.cmd = c;
            self.pos += 1;
            if matches!(c, b'Z' | b'z') {
                self.close()?;
                continue;
            }
            self.pos = skip_ws(self.b, self.pos);
            loop {
                self.set()?;
                let comma = self.sep();
                if self.at_number_start() {
                    continue;
                }
                if comma {
                    return Err(self.err("expected a number after ','"));
                }
                break;
            }
        }
    }

    fn at_number_start(&self) -> bool {
        matches!(self.b.get(self.pos), Some(b'0'..=b'9' | b'.' | b'+' | b'-'))
    }

    /// Skips whitespace and at most one comma; reports whether a comma was seen.
    fn sep(&mut self) -> bool {
        self.pos = skip_ws(self.b, self.pos);
        let comma = self.b.get(self.pos) == Some(&b',');
        if comma {
            self.pos = skip_ws(self.b, self.pos + 1);
        }
        comma
    }

    fn num(&mut self) -> Result<f64, String> {
        match scan_number(self.b, self.pos) {
            Ok((v, end)) => {
                self.pos = end;
                Ok(v)
            }
            Err(e) => Err(self.err(&e)),
        }
    }

    fn flag(&mut self) -> Result<bool, String> {
        match self.b.get(self.pos) {
            Some(b'0') => {
                self.pos += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.pos += 1;
                Ok(true)
            }
            _ => Err(self.err("expected arc flag 0 or 1")),
        }
    }

    fn args<const N: usize>(&mut self) -> Result<[f64; N], String> {
        let mut out = [0.0; N];
        for (k, slot) in out.iter_mut().enumerate() {
            if k > 0 {
                self.sep();
            }
            *slot = self.num()?;
        }
        Ok(out)
    }

    fn push(&mut self, seg: Seg) -> Result<(), String> {
        let finite = match seg {
            Seg::Move(x, y) | Seg::Line(x, y) => x.is_finite() && y.is_finite(),
            Seg::Cubic(a, b, c, d, e, f) => [a, b, c, d, e, f].iter().all(|v| v.is_finite()),
            Seg::Close => true,
        };
        if !finite {
            return Err(self.err("coordinate out of range"));
        }
        if self.segs.len() >= self.max {
            return Err(self.err(&format!("too many path segments (limit {})", self.max)));
        }
        self.segs.push(seg);
        Ok(())
    }

    fn ensure_move(&mut self) -> Result<(), String> {
        if self.need_move {
            self.push(Seg::Move(self.cx, self.cy))?;
            self.need_move = false;
        }
        Ok(())
    }

    fn line(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.ensure_move()?;
        self.push(Seg::Line(x, y))?;
        self.cx = x;
        self.cy = y;
        Ok(())
    }

    fn cubic(&mut self, c: [f64; 6]) -> Result<(), String> {
        self.ensure_move()?;
        self.push(Seg::Cubic(c[0], c[1], c[2], c[3], c[4], c[5]))?;
        self.cx = c[4];
        self.cy = c[5];
        Ok(())
    }

    /// Quadratic with control `(qx, qy)` to `(x, y)`, elevated to a cubic.
    fn quad(&mut self, qx: f64, qy: f64, x: f64, y: f64) -> Result<(), String> {
        let (x0, y0) = (self.cx, self.cy);
        let third = |p0: f64, q: f64| p0 / 3.0 + (q / 3.0) * 2.0;
        let third_end = |p2: f64, q: f64| p2 / 3.0 + (q / 3.0) * 2.0;
        self.cubic([third(x0, qx), third(y0, qy), third_end(x, qx), third_end(y, qy), x, y])
    }

    fn close(&mut self) -> Result<(), String> {
        if self.need_move {
            return Ok(()); // already closed
        }
        self.push(Seg::Close)?;
        self.cx = self.sx;
        self.cy = self.sy;
        self.need_move = true;
        self.prev = Prev::None;
        Ok(())
    }

    /// One argument set of the current command.
    fn set(&mut self) -> Result<(), String> {
        let rel = self.cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (self.cx, self.cy) } else { (0.0, 0.0) };
        let (cx, cy) = (self.cx, self.cy);
        match self.cmd.to_ascii_uppercase() {
            b'M' => {
                let [x, y] = self.args()?;
                let (x, y) = (ox + x, oy + y);
                self.push(Seg::Move(x, y))?;
                self.cx = x;
                self.cy = y;
                self.sx = x;
                self.sy = y;
                self.need_move = false;
                self.prev = Prev::None;
                self.cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let [x, y] = self.args()?;
                self.line(ox + x, oy + y)?;
                self.prev = Prev::None;
            }
            b'H' => {
                let [x] = self.args()?;
                self.line(ox + x, cy)?;
                self.prev = Prev::None;
            }
            b'V' => {
                let [y] = self.args()?;
                self.line(cx, oy + y)?;
                self.prev = Prev::None;
            }
            b'C' => {
                let [x1, y1, x2, y2, x, y] = self.args()?;
                let (x2, y2) = (ox + x2, oy + y2);
                self.cubic([ox + x1, oy + y1, x2, y2, ox + x, oy + y])?;
                self.prev = Prev::Cubic(x2, y2);
            }
            b'S' => {
                let [x2, y2, x, y] = self.args()?;
                let (x2, y2) = (ox + x2, oy + y2);
                let (x1, y1) = match self.prev {
                    Prev::Cubic(px, py) => (cx + (cx - px), cy + (cy - py)),
                    _ => (cx, cy),
                };
                self.cubic([x1, y1, x2, y2, ox + x, oy + y])?;
                self.prev = Prev::Cubic(x2, y2);
            }
            b'Q' => {
                let [qx, qy, x, y] = self.args()?;
                let (qx, qy) = (ox + qx, oy + qy);
                self.quad(qx, qy, ox + x, oy + y)?;
                self.prev = Prev::Quad(qx, qy);
            }
            b'T' => {
                let [x, y] = self.args()?;
                let (qx, qy) = match self.prev {
                    Prev::Quad(px, py) => (cx + (cx - px), cy + (cy - py)),
                    _ => (cx, cy),
                };
                self.quad(qx, qy, ox + x, oy + y)?;
                self.prev = Prev::Quad(qx, qy);
            }
            _ => self.arc_set(ox, oy)?,
        }
        Ok(())
    }

    fn arc_set(&mut self, ox: f64, oy: f64) -> Result<(), String> {
        let rx = self.num()?;
        self.sep();
        let ry = self.num()?;
        self.sep();
        let rot = self.num()?;
        self.sep();
        let large = self.flag()?;
        self.sep();
        let sweep = self.flag()?;
        self.sep();
        let x = ox + self.num()?;
        self.sep();
        let y = oy + self.num()?;
        if !x.is_finite() || !y.is_finite() {
            return Err(self.err("coordinate out of range"));
        }
        self.prev = Prev::None;
        match arc(self.cx, self.cy, rx, ry, rot, large, sweep, x, y) {
            Arc::Skip => Ok(()),
            Arc::Line => self.line(x, y),
            Arc::Invalid => Err(self.err("arc out of range")),
            Arc::Cubics { n, c } => {
                for seg in c.iter().take(n) {
                    self.cubic(*seg)?;
                }
                Ok(())
            }
        }
    }
}

enum Arc {
    /// Identical endpoints: the arc is omitted.
    Skip,
    /// A zero radius: a straight line.
    Line,
    /// Arithmetic left the finite range.
    Invalid,
    Cubics { n: usize, c: [[f64; 6]; 4] },
}

/// SVG 1.1 appendix F.6.5 (endpoint to centre) and F.6.6 (radius scaling),
/// then at most four cubics of at most 90 degrees each. The last cubic ends
/// exactly at `(x2, y2)`.
#[allow(clippy::too_many_arguments)]
fn arc(x1: f64, y1: f64, rx: f64, ry: f64, phi_deg: f64, large: bool, sweep: bool, x2: f64, y2: f64) -> Arc {
    if x1 == x2 && y1 == y2 {
        return Arc::Skip;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 {
        return Arc::Line;
    }
    let (sin_p, cos_p) = sin_cos_deg(phi_deg);
    // F.6.5 step 1. Halves first so that 1e308-sized inputs do not overflow.
    let dx = x1 / 2.0 - x2 / 2.0;
    let dy = y1 / 2.0 - y2 / 2.0;
    let xp = cos_p * dx + sin_p * dy;
    let yp = -sin_p * dx + cos_p * dy;
    // Work with the normalised point (u, v) = (x1'/rx, y1'/ry); sqrt(lambda) = hypot(u, v).
    let mut u = xp / rx;
    let mut v = yp / ry;
    let s = u.hypot(v);
    if s == 0.0 {
        return Arc::Line; // endpoints closer than the arithmetic can resolve
    }
    if s > 1.0 {
        // F.6.6: radii too small, scale them up.
        rx *= s;
        ry *= s;
        u /= s;
        v /= s;
    }
    // F.6.5 step 2.
    let uv = u * u + v * v;
    if uv == 0.0 {
        return Arc::Line;
    }
    let mut coef = ((1.0 - uv) / uv).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * v;
    let cyp = -coef * ry * u;
    // Step 3.
    let cx = cos_p * cxp - sin_p * cyp + (x1 / 2.0 + x2 / 2.0);
    let cy = sin_p * cxp + cos_p * cyp + (y1 / 2.0 + y2 / 2.0);
    // Step 4.
    let t1 = (v - cyp / ry).atan2(u - cxp / rx);
    let t2 = (-v - cyp / ry).atan2(-u - cxp / rx);
    let mut delta = t2 - t1;
    if !sweep && delta > 0.0 {
        delta -= TAU;
    } else if sweep && delta < 0.0 {
        delta += TAU;
    }
    if ![cx, cy, rx, ry, t1, delta].iter().all(|v| v.is_finite()) {
        return Arc::Invalid;
    }
    let n = ((delta.abs() / FRAC_PI_2 - 1e-9).ceil().clamp(1.0, 4.0)) as usize;
    let step = delta / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let map = |px: f64, py: f64| (cx + rx * cos_p * px - ry * sin_p * py, cy + rx * sin_p * px + ry * cos_p * py);
    let mut c = [[0.0; 6]; 4];
    for (i, out) in c.iter_mut().enumerate().take(n) {
        let a1 = t1 + step * i as f64;
        let a2 = a1 + step;
        let (s1, c1) = a1.sin_cos();
        let (s2, c2) = a2.sin_cos();
        let p1 = map(c1 - k * s1, s1 + k * c1);
        let p2 = map(c2 + k * s2, s2 - k * c2);
        let p3 = if i + 1 == n { (x2, y2) } else { map(c2, s2) };
        *out = [p1.0, p1.1, p2.0, p2.1, p3.0, p3.1];
    }
    Arc::Cubics { n, c }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn p(d: &str) -> Vec<Seg> {
        parse(d, 1_000_000).unwrap_or_else(|e| panic!("{d:?}: {e}"))
    }

    fn err(d: &str) -> String {
        parse(d, 1_000_000).unwrap_err()
    }

    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    fn assert_segs(got: &[Seg], want: &[Seg]) {
        assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
        for (g, w) in got.iter().zip(want) {
            let (a, b) = (flat(g), flat(w));
            assert_eq!(a.0, b.0, "{got:?} vs {want:?}");
            assert!(a.1.iter().zip(&b.1).all(|(x, y)| near(*x, *y, 1e-9)), "{got:?} vs {want:?}");
        }
    }

    fn flat(s: &Seg) -> (u8, Vec<f64>) {
        match *s {
            Seg::Move(x, y) => (0, vec![x, y]),
            Seg::Line(x, y) => (1, vec![x, y]),
            Seg::Cubic(a, b, c, d, e, f) => (2, vec![a, b, c, d, e, f]),
            Seg::Close => (3, vec![]),
        }
    }

    use Seg::{Close, Cubic, Line, Move};

    #[test]
    fn empty_and_whitespace() {
        assert_eq!(p(""), vec![]);
        assert_eq!(p("  \n\t "), vec![]);
        assert_eq!(parse("", 0).unwrap(), vec![]);
    }

    #[test]
    fn must_start_with_move() {
        for d in ["L 1 2", "1 2", "z", "Z", "C 1 2 3 4 5 6", " l1 1", "a1 1 0 0 0 1 1", ",M 1 2", "é"] {
            assert!(err(d).contains("must start with M"), "{d}: {}", err(d));
        }
        assert_eq!(err("L 1 2"), "path data: offset 0: path data must start with M or m");
        assert!(err("  L 1 2").contains("offset 2"));
    }

    #[test]
    fn moveto_and_implicit_lineto() {
        assert_segs(&p("M 1 2"), &[Move(1.0, 2.0)]);
        assert_segs(&p("M 1 2 3 4 5 6"), &[Move(1.0, 2.0), Line(3.0, 4.0), Line(5.0, 6.0)]);
        assert_segs(&p("m 1 2 3 4"), &[Move(1.0, 2.0), Line(4.0, 6.0)]);
        assert_segs(&p("M1,2,3,4"), &[Move(1.0, 2.0), Line(3.0, 4.0)]);
        assert_segs(&p("M1 2 M3 4"), &[Move(1.0, 2.0), Move(3.0, 4.0)]);
        assert_segs(&p("M1 2 m3 4"), &[Move(1.0, 2.0), Move(4.0, 6.0)]);
    }

    #[test]
    fn lines_abs_rel() {
        assert_segs(&p("M1 1 L 4 5 7 9"), &[Move(1.0, 1.0), Line(4.0, 5.0), Line(7.0, 9.0)]);
        assert_segs(&p("M1 1 l 3 4 3 4"), &[Move(1.0, 1.0), Line(4.0, 5.0), Line(7.0, 9.0)]);
        assert_segs(&p("M1 1 H 5 7"), &[Move(1.0, 1.0), Line(5.0, 1.0), Line(7.0, 1.0)]);
        assert_segs(&p("M1 1 h 5 2"), &[Move(1.0, 1.0), Line(6.0, 1.0), Line(8.0, 1.0)]);
        assert_segs(&p("M1 1 V 5 7"), &[Move(1.0, 1.0), Line(1.0, 5.0), Line(1.0, 7.0)]);
        assert_segs(&p("M1 1 v 5 2"), &[Move(1.0, 1.0), Line(1.0, 6.0), Line(1.0, 8.0)]);
    }

    #[test]
    fn cubics_abs_rel() {
        assert_segs(&p("M0 0 C 1 2 3 4 5 6"), &[Move(0.0, 0.0), Cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0)]);
        assert_segs(
            &p("M10 10 c 1 2 3 4 5 6"),
            &[Move(10.0, 10.0), Cubic(11.0, 12.0, 13.0, 14.0, 15.0, 16.0)],
        );
        // implicit repeat
        assert_segs(
            &p("M0 0 c 1 1 2 2 3 3 1 1 2 2 3 3"),
            &[Move(0.0, 0.0), Cubic(1.0, 1.0, 2.0, 2.0, 3.0, 3.0), Cubic(4.0, 4.0, 5.0, 5.0, 6.0, 6.0)],
        );
    }

    #[test]
    fn smooth_cubic_reflection() {
        // after C: reflect the second control point about the current point
        assert_segs(
            &p("M0 0 C 1 2 3 4 5 6 S 9 10 11 12"),
            &[
                Move(0.0, 0.0),
                Cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0),
                Cubic(7.0, 8.0, 9.0, 10.0, 11.0, 12.0),
            ],
        );
        // relative s
        assert_segs(
            &p("M0 0 c 1 2 3 4 5 6 s 4 4 6 6"),
            &[
                Move(0.0, 0.0),
                Cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0),
                Cubic(7.0, 8.0, 9.0, 10.0, 11.0, 12.0),
            ],
        );
        // S after S reflects again
        assert_segs(
            &p("M0 0 S 1 1 2 2 S 3 3 4 4"),
            &[Move(0.0, 0.0), Cubic(0.0, 0.0, 1.0, 1.0, 2.0, 2.0), Cubic(3.0, 3.0, 3.0, 3.0, 4.0, 4.0)],
        );
        // after a non-C command the first control is the current point
        assert_segs(
            &p("M0 0 L 5 5 S 6 6 7 7"),
            &[Move(0.0, 0.0), Line(5.0, 5.0), Cubic(5.0, 5.0, 6.0, 6.0, 7.0, 7.0)],
        );
        // after Q the first control is the current point (not a quad reflection)
        let s = p("M0 0 Q 2 2 4 0 S 6 6 7 7");
        let Seg::Cubic(x1, y1, ..) = s[2] else { panic!("{s:?}") };
        assert_eq!((x1, y1), (4.0, 0.0));
        // implicit repeat of S reflects too
        assert_segs(
            &p("M0 0 C 0 1 1 1 1 0 S 2 -1 2 0 3 1 3 0"),
            &[
                Move(0.0, 0.0),
                Cubic(0.0, 1.0, 1.0, 1.0, 1.0, 0.0),
                Cubic(1.0, -1.0, 2.0, -1.0, 2.0, 0.0),
                Cubic(2.0, 1.0, 3.0, 1.0, 3.0, 0.0),
            ],
        );
    }

    #[test]
    fn quadratic_is_exact_cubic_elevation() {
        // control points at 2/3 of the way from each end to Q
        assert_segs(
            &p("M0 0 Q 3 6 6 0"),
            &[Move(0.0, 0.0), Cubic(2.0, 4.0, 4.0, 4.0, 6.0, 0.0)],
        );
        assert_segs(
            &p("M1 1 q 3 6 6 0"),
            &[Move(1.0, 1.0), Cubic(3.0, 5.0, 5.0, 5.0, 7.0, 1.0)],
        );
        // the elevated cubic at t = 0.5 equals the quadratic at t = 0.5
        let s = p("M0 0 Q 10 20 30 0");
        let (Seg::Move(x0, y0), Seg::Cubic(a, b, c, d, e, f)) = (s[0], s[1]) else { panic!() };
        let mid = ((x0 + 3.0 * a + 3.0 * c + e) / 8.0, (y0 + 3.0 * b + 3.0 * d + f) / 8.0);
        assert!(near(mid.0, 0.25 * 0.0 + 0.5 * 10.0 + 0.25 * 30.0, 1e-12));
        assert!(near(mid.1, 0.5 * 20.0, 1e-12));
    }

    #[test]
    fn smooth_quadratic_reflection() {
        // T after Q reflects the control point: Q 3 6 6 0 then T 12 0 -> control (9,-6)
        assert_segs(
            &p("M0 0 Q 3 6 6 0 T 12 0"),
            &[
                Move(0.0, 0.0),
                Cubic(2.0, 4.0, 4.0, 4.0, 6.0, 0.0),
                Cubic(8.0, -4.0, 10.0, -4.0, 12.0, 0.0),
            ],
        );
        // T after T keeps reflecting the reflected control
        let s = p("M0 0 Q 3 6 6 0 T 12 0 T 18 0");
        assert_segs(
            &s[3..],
            &[Cubic(14.0, 4.0, 16.0, 4.0, 18.0, 0.0)],
        );
        // T after a non-Q uses the current point: a straight-ish quad
        assert_segs(
            &p("M0 0 L 3 0 T 6 0"),
            &[Move(0.0, 0.0), Line(3.0, 0.0), Cubic(3.0, 0.0, 4.0, 0.0, 6.0, 0.0)],
        );
        // T after C does not reflect the cubic control
        let s = p("M0 0 C 0 5 5 5 6 0 T 9 0");
        assert_segs(&s[2..], &[Cubic(6.0, 0.0, 7.0, 0.0, 9.0, 0.0)]);
        // relative t
        assert_segs(
            &p("M0 0 q 3 6 6 0 t 6 0"),
            &[
                Move(0.0, 0.0),
                Cubic(2.0, 4.0, 4.0, 4.0, 6.0, 0.0),
                Cubic(8.0, -4.0, 10.0, -4.0, 12.0, 0.0),
            ],
        );
    }

    #[test]
    fn close_and_new_subpath() {
        assert_segs(&p("M1 1 L 5 1 L 5 5 Z"), &[Move(1.0, 1.0), Line(5.0, 1.0), Line(5.0, 5.0), Close]);
        assert_segs(&p("M1 1 z"), &[Move(1.0, 1.0), Close]);
        // M after Z: ordinary
        assert_segs(&p("M1 1 L 2 2 z M 5 5"), &[Move(1.0, 1.0), Line(2.0, 2.0), Close, Move(5.0, 5.0)]);
        // a drawing command after Z starts at the subpath start with a Move
        assert_segs(
            &p("M1 1 L 5 1 L 5 5 z L 9 9"),
            &[Move(1.0, 1.0), Line(5.0, 1.0), Line(5.0, 5.0), Close, Move(1.0, 1.0), Line(9.0, 9.0)],
        );
        // relative commands after Z are relative to the subpath start
        assert_segs(
            &p("M1 1 l 4 0 4 4 z l 2 2"),
            &[Move(1.0, 1.0), Line(5.0, 1.0), Line(9.0, 5.0), Close, Move(1.0, 1.0), Line(3.0, 3.0)],
        );
        assert_segs(
            &p("M2 2 l 3 0 z m 1 1"),
            &[Move(2.0, 2.0), Line(5.0, 2.0), Close, Move(3.0, 3.0)],
        );
        // after Z the start of the next subpath is the old start for H/V/C/A
        let s = p("M1 1 l 4 0 z h 3 z v 3 z c 1 1 2 2 3 3");
        assert_eq!(s[4], Line(4.0, 1.0));
        assert_eq!(s[7], Line(1.0, 4.0));
        assert_eq!(s[9], Move(1.0, 1.0));
        // repeated Z collapses
        assert_segs(&p("M1 1 z z Z"), &[Move(1.0, 1.0), Close]);
        // S/T after Z do not reflect
        let s = p("M0 0 C 1 1 2 2 3 3 z S 5 5 6 6");
        assert_eq!(s[4], Cubic(0.0, 0.0, 5.0, 5.0, 6.0, 6.0));
        // Z, spacing and following commands without whitespace
        assert_segs(&p("M0 0L1 1zM2 2"), &[Move(0.0, 0.0), Line(1.0, 1.0), Close, Move(2.0, 2.0)]);
    }

    #[test]
    fn z_takes_no_arguments() {
        assert!(err("M0 0 z 1 2").contains("expected a command"));
        assert!(err("M0 0 Z,").contains("expected a command"));
    }

    #[test]
    fn numbers_without_separators() {
        assert_segs(&p("M1.5.5"), &[Move(1.5, 0.5)]);
        assert_segs(&p("M10-5"), &[Move(10.0, -5.0)]);
        assert_segs(&p("M1-2-3-4"), &[Move(1.0, -2.0), Line(-3.0, -4.0)]);
        assert_segs(&p("M.5.5.5.5"), &[Move(0.5, 0.5), Line(0.5, 0.5)]);
        assert_segs(&p("M1e1-1e-1"), &[Move(10.0, -0.1)]);
        assert!(err("M1,2,L3,4").contains("after ','"));
    }

    #[test]
    fn arc_flags_without_separators() {
        let a = p("M0 0 a1 1 0 00.5.5");
        let b = p("M0 0 a 1 1 0 0 0 0.5 0.5");
        assert_segs(&a, &b);
        assert_segs(&p("M0 0 a1 1 0 1110 10"), &p("M0 0 a 1 1 0 1 1 10 10"));
        let c = p("M0 0 A 5 5 0 1 1 10 0");
        let d = p("M0 0 A5 5 0 1110 0");
        assert_segs(&c, &d);
        // flags may be separated by commas / spaces / nothing
        assert_segs(&p("M0 0 a 3 3 0 0,1 4,0"), &p("M0 0 a3 3 0 014 0"));
        // repeated arcs with packed flags
        let r = p("M0 0 a1 1 0 00.5.5 1 1 0 00.5.5");
        let r2 = p("M0 0 a1 1 0 0 0 .5 .5 a1 1 0 0 0 .5 .5");
        assert_segs(&r, &r2);
    }

    #[test]
    fn bad_flags() {
        for d in ["M0 0 a1 1 0 2 0 1 1", "M0 0 a1 1 0 0 2 1 1", "M0 0 a1 1 0 .5 0 1 1", "M0 0 a1 1 0 -1 0 1 1", "M0 0 a1 1 0 1"] {
            assert!(err(d).contains("command 'a'"), "{d}: {}", err(d));
        }
        assert!(err("M0 0 a1 1 0 2 0 1 1").contains("flag"));
        assert!(err("M0 0 a1 1 0 2 0 1 1").contains("offset 12"), "{}", err("M0 0 a1 1 0 2 0 1 1"));
    }

    fn cubic_at(p0: (f64, f64), c: [f64; 6], t: f64) -> (f64, f64) {
        let m = 1.0 - t;
        let w = [m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t];
        (
            w[0] * p0.0 + w[1] * c[0] + w[2] * c[2] + w[3] * c[4],
            w[0] * p0.1 + w[1] * c[1] + w[2] * c[3] + w[3] * c[5],
        )
    }

    #[test]
    fn quarter_circle_control_points() {
        let k = 4.0 / 3.0 * (std::f64::consts::FRAC_PI_8).tan(); // 0.5522847498...
        assert!(near(k, 0.552_284_749_830_793_4, 1e-12));
        let s = p("M 1 0 A 1 1 0 0 1 0 1");
        assert_eq!(s.len(), 2);
        let Seg::Cubic(a, b, c, d, e, f) = s[1] else { panic!("{s:?}") };
        for (got, want) in [(a, 1.0), (b, k), (c, k), (d, 1.0), (e, 0.0), (f, 1.0)] {
            assert!(near(got, want, 1e-9), "{s:?}");
        }
        // the other direction: sweep 0 goes the long way round the other side
        let s = p("M 1 0 A 1 1 0 0 0 0 -1");
        let Seg::Cubic(a, b, c, d, e, f) = s[1] else { panic!("{s:?}") };
        for (got, want) in [(a, 1.0), (b, -k), (c, k), (d, -1.0), (e, 0.0), (f, -1.0)] {
            assert!(near(got, want, 1e-9), "{s:?}");
        }
    }

    #[test]
    fn half_circle_is_two_cubics_with_exact_end() {
        let s = p("M 0 0 A 5 5 0 0 1 10 0");
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], Move(0.0, 0.0));
        let Seg::Cubic(.., e, f) = s[2] else { panic!() };
        assert_eq!((e, f), (10.0, 0.0));
        let Seg::Cubic(.., mx, my) = s[1] else { panic!() };
        // sweep=1 from (0,0) to (10,0), y down: passes through (5, -5)... or (5, 5): check radius
        assert!(near(mx, 5.0, 1e-9) && near(my.abs(), 5.0, 1e-9), "{mx} {my}");
    }

    #[test]
    fn arc_zero_radius_and_identical_endpoints() {
        assert_segs(&p("M1 1 A 0 5 0 0 1 4 5"), &[Move(1.0, 1.0), Line(4.0, 5.0)]);
        assert_segs(&p("M1 1 A 5 0 0 0 1 4 5"), &[Move(1.0, 1.0), Line(4.0, 5.0)]);
        assert_segs(&p("M1 1 a -0 -0 0 0 1 3 4"), &[Move(1.0, 1.0), Line(4.0, 5.0)]);
        assert_segs(&p("M1 1 A 5 5 0 0 1 1 1"), &[Move(1.0, 1.0)]);
        assert_segs(&p("M1 1 a 5 5 0 1 1 0 0"), &[Move(1.0, 1.0)]);
        // zero radius with identical endpoints: nothing
        assert_segs(&p("M1 1 A 0 0 0 0 0 1 1"), &[Move(1.0, 1.0)]);
        // the current point still advances correctly after a skipped arc
        assert_segs(&p("M1 1 a 5 5 0 0 1 0 0 l 1 1"), &[Move(1.0, 1.0), Line(2.0, 2.0)]);
    }

    #[test]
    fn arc_negative_radii_use_absolute_value() {
        assert_eq!(p("M 1 0 A -1 -1 0 0 1 0 1"), p("M 1 0 A 1 1 0 0 1 0 1"));
    }

    #[test]
    fn arc_radii_scaled_up_when_too_small() {
        // Radius 1 cannot span 10 apart: it is scaled to 5 and the arc is a half circle.
        let s = p("M0 0 A 1 1 0 0 1 10 0");
        assert_eq!(s.len(), 3);
        let Seg::Cubic(.., mx, my) = s[1] else { panic!() };
        assert!(near(mx, 5.0, 1e-9) && near(my.abs(), 5.0, 1e-9), "{mx} {my}");
        // large-arc flag is irrelevant after scaling (centre is the midpoint)
        assert_segs(&p("M0 0 A 1 1 0 1 1 10 0"), &p("M0 0 A 1 1 0 0 1 10 0"));
        // elliptical scaling keeps the ratio rx:ry = 2:1
        let s = p("M0 0 A 2 1 0 0 1 40 0");
        let Seg::Cubic(.., mx, my) = s[1] else { panic!() };
        assert!(near(mx, 20.0, 1e-9) && near(my.abs(), 10.0, 1e-9), "{mx} {my}");
    }

    /// Tiny deterministic generator (no external crates).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
        }
        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next()
        }
    }

    #[test]
    fn arcs_match_exact_ellipse() {
        let mut rng = Lcg(12345);
        let mut checked = 0;
        for _ in 0..3000 {
            let rx = rng.range(0.5, 3.0);
            let ry = rng.range(0.5, 3.0);
            let phi = rng.range(-180.0, 180.0);
            let (cx, cy) = (rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
            let th1 = rng.range(-3.0, 3.0);
            let mag = rng.range(0.2, 6.0);
            if (mag - std::f64::consts::PI).abs() < 0.05 {
                continue;
            }
            let sweep_pos = rng.next() < 0.5;
            let dth = if sweep_pos { mag } else { -mag };
            let (sp, cp) = phi.to_radians().sin_cos();
            let pt = |t: f64| {
                let (ex, ey) = (rx * t.cos(), ry * t.sin());
                (cx + cp * ex - sp * ey, cy + sp * ex + cp * ey)
            };
            let (x1, y1) = pt(th1);
            let (x2, y2) = pt(th1 + dth);
            let large = mag > std::f64::consts::PI;
            let d = format!(
                "M {x1:e} {y1:e} A {rx:e} {ry:e} {phi:e} {} {} {x2:e} {y2:e}",
                u8::from(large),
                u8::from(sweep_pos)
            );
            let segs = p(&d);
            let n = (mag / FRAC_PI_2 - 1e-9).ceil() as usize;
            assert_eq!(segs.len(), 1 + n, "{d}");
            // the text round trip of {:e} is exact
            let Seg::Move(sx, sy) = segs[0] else { panic!() };
            assert_eq!((sx, sy), (x1, y1));
            let mut cur = (sx, sy);
            for (i, s) in segs[1..].iter().enumerate() {
                let Seg::Cubic(a, b, c, dd, e, f) = *s else { panic!("{d}: {s:?}") };
                let end = if i + 1 == n { (x2, y2) } else { pt(th1 + dth * (i + 1) as f64 / n as f64) };
                if i + 1 == n {
                    assert_eq!((e, f), (x2, y2), "{d}: end must be exact");
                } else {
                    assert!(near(e, end.0, 1e-9) && near(f, end.1, 1e-9), "{d}: seg {i} end");
                }
                let mid = cubic_at(cur, [a, b, c, dd, e, f], 0.5);
                let want = pt(th1 + dth * (i as f64 + 0.5) / n as f64);
                assert!(near(mid.0, want.0, 1e-3) && near(mid.1, want.1, 1e-3), "{d}: seg {i} mid {mid:?} vs {want:?}");
                cur = (e, f);
                checked += 1;
            }
        }
        assert!(checked > 5000);
    }

    #[test]
    fn arc_segments_are_at_most_90_degrees() {
        for (sweep_deg, expect) in [(45.0f64, 1usize), (90.0, 1), (91.0, 2), (180.0, 2), (181.0, 3), (270.0, 3), (271.0, 4), (350.0, 4)] {
            let t = sweep_deg.to_radians();
            let (x2, y2) = (t.cos(), t.sin());
            let large = u8::from(sweep_deg > 180.0);
            let s = p(&format!("M 1 0 A 1 1 0 {large} 1 {x2:e} {y2:e}"));
            assert_eq!(s.len() - 1, expect, "{sweep_deg}");
        }
    }

    #[test]
    fn rotated_arc_is_exact_at_endpoints() {
        let s = p("M 10 20 A 30 10 45 0 1 50 60");
        let Seg::Cubic(.., e, f) = *s.last().unwrap() else { panic!() };
        assert_eq!((e, f), (50.0, 60.0));
        assert_eq!(s[0], Move(10.0, 20.0));
        // each end lies on the same ellipse (distance check through the centre solution is
        // covered by arcs_match_exact_ellipse); here: all values finite
        assert!(s.iter().all(|s| flat(s).1.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn relative_arc() {
        let a = p("M 10 10 a 5 5 0 0 1 10 0");
        let b = p("M 10 10 A 5 5 0 0 1 20 10");
        assert_eq!(a, b);
    }

    #[test]
    fn error_offsets_and_commands() {
        assert_eq!(err("M 1 2 L 3"), "path data: offset 9, command 'L': expected a number");
        assert!(err("M 1 x").contains("offset 4"), "{}", err("M 1 x"));
        assert!(err("M 1 x").contains("command 'M'"));
        assert!(err("M 1 2 X 3 4").contains("offset 6"));
        assert!(err("M 1 2 X 3 4").contains("'X'"));
        assert!(err("M 1 2 L 3 4 5").contains("offset 13"), "{}", err("M 1 2 L 3 4 5"));
        assert!(err("M 1 2 C 1 2 3 4 5").contains("command 'C'"));
        assert!(err("M 1 2 L 3,").contains("offset 10") || err("M 1 2 L 3,").contains("expected"));
        assert!(err("M 1 2 L 3 4,").contains("after ','"));
        assert!(err("M 1,,2").contains("offset 4"));
        assert!(err("M,1 2").contains("offset 1"));
        assert!(err("M 1 2 é").contains("expected a command"));
        assert!(err("M 1 2 H").contains("command 'H'"));
        assert!(err("M 1 2 H 1e").contains("command"));
        assert!(err("M 1 2 L 1 2 3 4 5 6 7").contains("offset"));
    }

    #[test]
    fn rejects_garbage_numbers() {
        for d in ["M 0x10 0", "M inf 0", "M NaN 0", "M 1 2 L ++1 2", "M 1 2 L 1 - 2", "M 1 2 L 1 2e", "M . 1", "M 1 2 L 1 ."] {
            assert!(parse(d, 100).is_err(), "{d}");
        }
    }

    #[test]
    fn max_segs_boundary() {
        let d = "M0 0 L1 1 L2 2";
        assert_eq!(parse(d, 3).unwrap().len(), 3);
        let e = parse(d, 2).unwrap_err();
        assert!(e.contains("limit 2"), "{e}");
        assert!(parse("M0 0", 0).unwrap_err().contains("limit 0"));
        assert_eq!(parse("M0 0", 1).unwrap().len(), 1);
        // a closed subpath counts Move + Line + Close
        assert_eq!(parse("M0 0 L1 1 z", 3).unwrap().len(), 3);
        assert!(parse("M0 0 L1 1 z", 2).is_err());
        // an arc counts each cubic; a Move emitted after Z counts too
        assert_eq!(parse("M1 0 A 1 1 0 0 1 -1 0", 3).unwrap().len(), 3);
        assert!(parse("M1 0 A 1 1 0 0 1 -1 0", 2).is_err());
        assert_eq!(parse("M0 0 z L1 1", 4).unwrap().len(), 4);
        assert!(parse("M0 0 z L1 1", 3).is_err());
    }

    #[test]
    fn one_megabyte_finishes_quickly() {
        let mut d = String::from("M0 0");
        while d.len() < 1_000_000 {
            d.push_str("l1.5-2.5 c1 2 3 4 5 6 ");
        }
        let t = Instant::now();
        let s = parse(&d, usize::MAX).unwrap();
        assert!(s.len() > 70_000);
        assert!(t.elapsed().as_secs_f64() < 1.0, "{:?}", t.elapsed());
        // the same data stops early at a small limit
        let t = Instant::now();
        assert!(parse(&d, 1000).is_err());
        assert!(t.elapsed().as_secs_f64() < 0.5);
    }

    #[test]
    fn dense_one_byte_segments() {
        let d = format!("M0 0{}", "1 1".repeat(300_000).replace("1 1", "l1 1"));
        let t = Instant::now();
        assert_eq!(parse(&d, usize::MAX).unwrap().len(), 300_001);
        assert!(t.elapsed().as_secs_f64() < 1.0);
    }

    #[test]
    fn huge_numbers() {
        assert!(err("M 1e999 0").contains("out of range"));
        assert!(err("M 0 -1e999").contains("out of range"));
        assert!(err("M 1e308 0 l 1e308 0").contains("out of range"));
        assert!(err("M 1e308 0 h 1e308").contains("out of range"));
        assert!(err("M 0 1e308 v 1e308").contains("out of range"));
        assert!(err("M 1e308 1e308 c 0 0 0 0 1e308 1e308").contains("out of range"));
        assert!(err("M 1e308 0 q 1e308 0 1e308 0").contains("out of range"));
        assert!(err("M 1e308 0 a 1 1 0 0 1 1e308 0").contains("out of range"));
        assert!(err("M 1e308 0 m 1e308 0").contains("out of range"));
        assert!(err("M 0 0 C 0 0 -1e308 0 1e308 0 S 1e308 0 0 0").contains("out of range"));
        assert!(err("M 0 0 Q -1e308 0 1e308 0 T 0 0").contains("out of range"));
        // large but representable
        assert_eq!(p("M 1e308 -1e308 L -1e308 1e308").len(), 2);
        assert_eq!(p("M 1e308 0 l -1e308 0 l 1e308 0").len(), 3);
        assert!(p("M 0 0 q 1e308 0 1e308 0").len() == 2);
        // tiny values underflow quietly to zero
        assert_eq!(p("M 1e-999 0"), vec![Move(0.0, 0.0)]);
    }

    #[test]
    fn extreme_arcs_never_panic_or_produce_nan() {
        let cases = [
            "M 0 0 A 1e308 1e308 0 0 1 1e308 0",
            "M 0 0 A 1e-300 1e-300 0 0 1 100 0",
            "M 0 0 A 1e-300 1 30 1 1 1e-200 1e-200",
            "M 1e308 1e308 A 1 1 0 0 1 -1e308 -1e308",
            "M 0 0 A 1e308 1e-308 90 1 0 5 5",
            "M 0 0 A 3 4 1e308 1 1 5 5",
            "M 0 0 A 3 4 -720.5 0 1 5 5",
            "M 5e-324 0 A 1 1 0 0 1 0 5e-324",
            "M 0 0 a 1 1 0 0 1 1e-200 0",
            "M 0 0 A 1e155 1e155 0 1 1 1e155 1e155",
        ];
        for d in cases {
            if let Ok(segs) = parse(d, 100) {
                for s in segs {
                    assert!(flat(&s).1.iter().all(|v| v.is_finite()), "{d}: {s:?}");
                }
            }
        }
    }

    const SAMPLE: &str = "M10 10 h 20 v 20 H 5 V 5 L1 2 l 3 4 C 1 2 3 4 5 6 c 1 1 2 2 3 3 S 1 2 3 4 s 1 2 3 4 \
        Q 1 2 3 4 q 1 2 3 4 T 5 6 t 7 8 A 5 5 30 1 0 20 20 a 5 5 0 0 1 10 -10 z m 1 1 l 5.5.5 5e1-1e-1 Z \
        M1,2,3,4 a1 1 0 00.5.5 1 1 0 11-.5-.5";

    #[test]
    fn sample_is_valid() {
        let s = p(SAMPLE);
        assert!(s.len() > 20);
        assert_eq!(s[0], Move(10.0, 10.0));
    }

    #[test]
    fn every_truncation_of_a_long_sample_is_handled() {
        assert!(SAMPLE.is_ascii());
        for n in 0..=SAMPLE.len() {
            match parse(&SAMPLE[..n], 10_000) {
                Ok(segs) => {
                    if !segs.is_empty() {
                        assert!(matches!(segs[0], Move(..)));
                    }
                    assert!(segs.iter().all(|s| flat(s).1.iter().all(|v| v.is_finite())));
                }
                Err(e) => assert!(e.starts_with("path data: offset "), "{n}: {e}"),
            }
        }
    }

    #[test]
    fn truncation_mid_command_is_an_error_not_partial() {
        assert!(parse("M 1 2 L 3", 100).is_err());
        assert!(parse("M 1 2 C 1 2 3 4 5", 100).is_err());
        assert!(parse("M 1 2 A 1 1 0 0 1 5", 100).is_err());
        assert!(parse("M 1 2 L 3 4", 100).is_ok());
    }

    #[test]
    fn multibyte_and_control_bytes_do_not_panic() {
        for d in ["M 1 2 L 3 4 é", "M é", "M 1 2 \u{0}", "M 1 2 L 3 4 💥 5", "M1 2\u{a0}L 3 4", "\u{feff}M 1 2", "M 1 2 l 1 1 \u{301}"] {
            assert!(parse(d, 100).is_err(), "{d:?}");
        }
        // all whitespace kinds separate
        assert_eq!(p("M\t1\n2\r\x0cL 3 4").len(), 2);
    }

    #[test]
    fn long_single_number_is_fine() {
        let d = format!("M {} 0", "1".repeat(400));
        assert!(err(&d).contains("out of range"));
        let d = format!("M 0.{} 0", "1".repeat(100_000));
        assert_eq!(p(&d).len(), 1);
    }
}
