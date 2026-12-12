//! The element tree into a display list (design sections 3 to 6).
//!
//! Two passes keep hostile input cheap. `analyze` walks the element tree once and parses every attribute of
//! every element exactly once into a `Node` (so a 1 MB `d` or `style` attribute costs 1 MB of work however many
//! times a `use` repeats it). `Expand` then walks the nodes, resolving inheritance and `use`, and appends one
//! `Item` per painted shape. The element, depth and segment limits are counted during that walk, so a bomb fails
//! before it allocates.
//!
//! Both passes recurse, but never deeper than `MAX_SVG_DEPTH` (the XML parser and the depth check bound them).

use super::path::{self, Seg};
use super::value::{self, Matrix, Paint};
use super::xml::{Child, Element};
use super::emit;
use super::{MAX_SVG_DEPTH, MAX_SVG_ELEMENTS, MAX_SVG_SEGMENTS, MAX_SVG_TEXT_BYTES};
use crate::{Family, Font, MAX_COORD};
use std::collections::HashMap;
use std::sync::Arc;

/// Control-point distance of a quarter-circle Bézier, as a fraction of the radius.
const KAPPA: f64 = 0.552_284_749_830_793_4;
/// CSS: 1 px = 0.75 pt.
const PX_PT: f64 = 0.75;
/// The root viewport's sides, in points, are between these.
const MIN_SIDE_PT: f64 = 1e-6;
const MAX_SIDE_PT: f64 = 1e9;

/// Opacity is kept in ten-thousandths.
pub(crate) const OPAQUE: u16 = 10_000;

/// A parsed SVG: the root viewport and the items to draw, in paint order.
#[derive(Debug)]
pub(crate) struct Doc {
    /// Size of the root viewport in points.
    pub width: f64,
    pub height: f64,
    /// `viewBox` as `[min-x, min-y, width, height]` in user units.
    pub view_box: [f64; 4],
    /// `preserveAspectRatio` alignment as the fraction of free space before the box (x, y); `None` is `none`.
    pub align: Option<(f64, f64)>,
    pub slice: bool,
    pub items: Vec<Item>,
    /// Elements and path segments the build counted after `use` expansion, which `MAX_SVG_ELEMENTS` and
    /// `MAX_SVG_SEGMENTS` bound for this SVG and `SvgHeld` adds up for a document.
    pub elements: usize,
    pub segments: usize,
    /// Segments of the clip regions the build made: one copy for every element a `clip-path` clips, where the uses of
    /// a path share one. The display list holds them only for the items that draw under the clip (a clip no item
    /// draws under is dropped when its element is left), so this is an upper bound on what is held. `segments`
    /// charges the same clips too, once where the clip is made and once more for every item that writes it, so
    /// `segments - clip_segments` is not the path segments.
    pub clip_segments: usize,
}

/// One painted shape or text run with everything resolved: no state is inherited from another item.
#[derive(Debug)]
pub(crate) struct Item {
    /// The element's transform from its user space to the root user space (all ancestors included).
    pub matrix: Matrix,
    pub fill: Option<Fill>,
    pub even_odd: bool,
    pub stroke: Option<Stroke>,
    /// Fill and stroke opacity in ten-thousandths; `OPAQUE` for a paint the item does not use.
    pub fill_op: u16,
    pub stroke_op: u16,
    /// The clips of the element and of every ancestor, outermost first; the item shows only where all hold.
    pub clips: Vec<Arc<Clip>>,
    pub shape: Shape,
}

/// One clip region, already in the root user space. An item is drawn inside every clip that applies to it.
#[derive(Debug)]
pub(crate) struct Clip {
    pub segs: Vec<Seg>,
    pub even_odd: bool,
}

#[derive(Debug)]
pub(crate) struct Stroke {
    pub paint: Fill,
    pub width: f64,
    /// PDF line cap: 0 butt, 1 round, 2 square.
    pub cap: u8,
    /// PDF line join: 0 miter, 1 round, 2 bevel.
    pub join: u8,
    pub miter: f64,
    /// An even number of entries (an odd list is repeated once) or empty for a solid line.
    pub dash: Arc<[f64]>,
    pub dash_offset: f64,
}

/// What an item is painted with: a colour, or a gradient with the matrix from its own space (its coordinates as
/// written, after `gradientTransform` and, for bounding-box units, the box mapping) to the item's user space.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Fill {
    Rgb([f64; 3]),
    Gradient(Arc<Gradient>, Box<Matrix>),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Gradient {
    pub geom: Geom,
    /// At least two stops, offsets strictly increasing from 0 to 1 (after `build` has separated equal ones).
    pub stops: Vec<Stop>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Geom {
    /// Start and end points.
    Linear { x1: f64, y1: f64, x2: f64, y2: f64 },
    /// Centre, radius and focal point.
    Radial { cx: f64, cy: f64, r: f64, fx: f64, fy: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stop {
    pub offset: f64,
    pub rgb: [f64; 3],
}

#[derive(Debug)]
pub(crate) enum Shape {
    Path(Arc<[Seg]>),
    /// A run in a built-in face with its anchor already applied: `x` is the start of the text.
    Text { font: Font, size: f64, x: f64, y: f64, text: Arc<str> },
}

// ---- properties -------------------------------------------------------------------------------------------

/// The inherited presentation properties of an element, fully resolved.
#[derive(Clone)]
struct Style {
    fill: Paint,
    stroke: Paint,
    color: [f64; 3],
    stroke_width: f64,
    cap: u8,
    join: u8,
    miter: f64,
    dash: Arc<[f64]>,
    dash_offset: f64,
    even_odd: bool,
    fill_opacity: f64,
    stroke_opacity: f64,
    family: Family,
    bold: bool,
    italic: bool,
    font_size: f64,
    /// 0 start, 1 middle, 2 end.
    anchor: u8,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            fill: Paint::Rgb(0.0, 0.0, 0.0),
            stroke: Paint::None,
            color: [0.0; 3],
            stroke_width: 1.0,
            cap: 0,
            join: 0,
            miter: 4.0,
            dash: Arc::from(Vec::new()),
            dash_offset: 0.0,
            even_odd: false,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            family: Family::Sans,
            bold: false,
            italic: false,
            font_size: 16.0,
            anchor: 0,
        }
    }
}

/// The properties one element specifies (`None` inherits). `opacity` and `display` do not inherit.
#[derive(Default)]
struct Props {
    fill: Option<Paint>,
    stroke: Option<Paint>,
    color: Option<[f64; 3]>,
    stroke_width: Option<f64>,
    cap: Option<u8>,
    join: Option<u8>,
    miter: Option<f64>,
    dash: Option<Arc<[f64]>>,
    dash_offset: Option<f64>,
    even_odd: Option<bool>,
    fill_opacity: Option<f64>,
    stroke_opacity: Option<f64>,
    family: Option<Family>,
    bold: Option<bool>,
    italic: Option<bool>,
    font_size: Option<f64>,
    anchor: Option<u8>,
    opacity: Option<f64>,
    display_none: bool,
    clip_rule: Option<bool>,
    /// `clip-path`: `Some(None)` is `none`, `Some(Some(id))` is `url(#id)`. It does not inherit.
    clip_path: Option<Option<String>>,
    /// `stop-color` and `stop-opacity` of a `stop`; they do not inherit.
    stop_color: Option<Paint>,
    stop_opacity: Option<f64>,
}

impl Props {
    fn apply(&self, base: &Style) -> Style {
        let mut s = base.clone();
        if let Some(v) = &self.fill {
            s.fill = v.clone();
        }
        if let Some(v) = &self.stroke {
            s.stroke = v.clone();
        }
        if let Some(v) = self.color {
            s.color = v;
        }
        if let Some(v) = self.stroke_width {
            s.stroke_width = v;
        }
        if let Some(v) = self.cap {
            s.cap = v;
        }
        if let Some(v) = self.join {
            s.join = v;
        }
        if let Some(v) = self.miter {
            s.miter = v;
        }
        if let Some(v) = &self.dash {
            s.dash = v.clone();
        }
        if let Some(v) = self.dash_offset {
            s.dash_offset = v;
        }
        if let Some(v) = self.even_odd {
            s.even_odd = v;
        }
        if let Some(v) = self.fill_opacity {
            s.fill_opacity = v;
        }
        if let Some(v) = self.stroke_opacity {
            s.stroke_opacity = v;
        }
        if let Some(v) = self.family {
            s.family = v;
        }
        if let Some(v) = self.bold {
            s.bold = v;
        }
        if let Some(v) = self.italic {
            s.italic = v;
        }
        if let Some(v) = self.font_size {
            s.font_size = v;
        }
        if let Some(v) = self.anchor {
            s.anchor = v;
        }
        s
    }
}

/// Properties accepted and ignored: rendering hints.
const IGNORED_PROPS: [&str; 2] = ["shape-rendering", "text-rendering"];

/// Properties accepted only with their default value, which changes nothing.
const DEFAULT_ONLY_PROPS: [(&str, &str); 13] = [
    ("mask", "none"),
    ("filter", "none"),
    ("marker", "none"),
    ("marker-start", "none"),
    ("marker-mid", "none"),
    ("marker-end", "none"),
    ("vector-effect", "none"),
    ("paint-order", "normal"),
    ("visibility", "visible"),
    ("overflow", "hidden"),
    ("text-decoration", "none"),
    ("letter-spacing", "normal"),
    ("word-spacing", "normal"),
];

enum Set {
    Done,
    Unknown,
}

/// The built-in family of the first name of a `font-family` list that has one (sans-serif if none).
fn parse_family(v: &str) -> Family {
    for fam in v.split(',') {
        let f = fam.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_ascii_lowercase();
        match f.as_str() {
            "monospace" | "courier" | "courier new" => return Family::Mono,
            "helvetica" | "arial" | "sans-serif" => return Family::Sans,
            "serif" | "times" | "times new roman" | "georgia" => return Family::Serif,
            _ => {}
        }
    }
    Family::Sans
}

/// `font-style`: `italic` and `oblique` (with or without an angle) slant the face, `normal` does not; any other
/// value is ignored, as the property always was.
fn parse_italic(v: &str) -> Option<bool> {
    match v.split_ascii_whitespace().next()?.to_ascii_lowercase().as_str() {
        "italic" | "oblique" => Some(true),
        "normal" => Some(false),
        _ => None,
    }
}

fn parse_weight(v: &str) -> Result<bool, String> {
    match v.trim() {
        "normal" | "lighter" => Ok(false),
        "bold" | "bolder" => Ok(true),
        n => match n.parse::<u32>() {
            Ok(w) if (1..=1000).contains(&w) => Ok(w >= 600),
            _ => Err(format!("invalid font-weight \"{n}\"")),
        },
    }
}

fn nonneg(v: f64, what: &str) -> Result<f64, String> {
    if v < 0.0 {
        Err(format!("{what} must not be negative, got {v}"))
    } else {
        Ok(v)
    }
}

fn pick<T: Copy>(v: &str, table: &[(&str, T)], what: &str) -> Result<T, String> {
    let t = v.trim();
    table
        .iter()
        .find(|(k, _)| *k == t)
        .map(|&(_, x)| x)
        .ok_or_else(|| format!("invalid {what} \"{t}\""))
}

/// Sets one presentation property from an attribute or a `style` declaration. `Unknown` for a name that is
/// not a property this module knows.
fn set_prop(p: &mut Props, name: &str, value: &str) -> Result<Set, String> {
    let v = value.trim();
    let inherit = v == "inherit";
    match name {
        "opacity" | "display" | "stop-color" | "stop-opacity" if inherit => return Err("`inherit` is not supported".to_string()),
        "opacity" => p.opacity = Some(value::parse_opacity(v)?),
        "display" => match v {
            "none" => p.display_none = true,
            "inline" | "block" => p.display_none = false,
            _ => return Err(format!("invalid display \"{v}\" (none, inline or block)")),
        },
        _ if inherit && PROPS.contains(&name) => {}
        "fill" => p.fill = Some(value::parse_paint(v)?),
        "stroke" => p.stroke = Some(value::parse_paint(v)?),
        "color" => match value::parse_paint(v)? {
            Paint::Rgb(r, g, b) => p.color = Some([r, g, b]),
            Paint::CurrentColor => {}
            Paint::None => return Err("color must be a colour, not none".to_string()),
            Paint::Url(_) => return Err("color must be a colour, not a paint server".to_string()),
        },
        "stop-color" => p.stop_color = Some(value::parse_paint(v)?),
        "stop-opacity" => p.stop_opacity = Some(value::parse_opacity(v)?),
        "stroke-width" => p.stroke_width = Some(nonneg(value::parse_length(v)?, "stroke-width")?),
        "stroke-linecap" => p.cap = Some(pick(v, &[("butt", 0u8), ("round", 1), ("square", 2)], "stroke-linecap")?),
        "stroke-linejoin" => p.join = Some(pick(v, &[("miter", 0u8), ("round", 1), ("bevel", 2)], "stroke-linejoin")?),
        "stroke-miterlimit" => {
            let m = value::parse_number(v)?;
            if m < 1.0 {
                return Err(format!("stroke-miterlimit must be at least 1, got {m}"));
            }
            p.miter = Some(m);
        }
        "stroke-dasharray" => {
            let mut d = value::parse_dasharray(v)?;
            if !d.is_empty() && d.iter().all(|&x| emit::writes_zero(x)) {
                return Err("every entry is below 0.00005, which is written as 0 (a dash array of zeros is invalid in PDF)".to_string());
            }
            if d.len() % 2 == 1 {
                d.extend_from_within(..);
            }
            p.dash = Some(Arc::from(d));
        }
        "stroke-dashoffset" => p.dash_offset = Some(value::parse_length(v)?),
        "fill-rule" => p.even_odd = Some(pick(v, &[("nonzero", false), ("evenodd", true)], "fill-rule")?),
        "fill-opacity" => p.fill_opacity = Some(value::parse_opacity(v)?),
        "stroke-opacity" => p.stroke_opacity = Some(value::parse_opacity(v)?),
        "font-family" => p.family = Some(parse_family(v)),
        "font-style" => p.italic = parse_italic(v),
        "font-size" => p.font_size = Some(nonneg(value::parse_length(v)?, "font-size")?),
        "font-weight" => p.bold = Some(parse_weight(v)?),
        "text-anchor" => p.anchor = Some(pick(v, &[("start", 0u8), ("middle", 1), ("end", 2)], "text-anchor")?),
        "clip-rule" => p.clip_rule = Some(pick(v, &[("nonzero", false), ("evenodd", true)], "clip-rule")?),
        "clip-path" => p.clip_path = Some(parse_clip_ref(v)?),
        _ if IGNORED_PROPS.contains(&name) => {}
        _ => match DEFAULT_ONLY_PROPS.iter().find(|(k, _)| *k == name) {
            Some((_, ok)) => {
                if v != *ok {
                    return Err(format!("is not supported (only \"{ok}\"), got \"{v}\""));
                }
            }
            None => return Ok(Set::Unknown),
        },
    }
    Ok(Set::Done)
}

/// The inheriting properties `set_prop` handles (`inherit` leaves them alone).
const PROPS: [&str; 17] = [
    "fill",
    "stroke",
    "color",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "fill-rule",
    "fill-opacity",
    "stroke-opacity",
    "font-family",
    "font-size",
    "font-weight",
    "text-anchor",
    "clip-rule",
];

// ---- pass 1: elements into nodes --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Svg,
    G,
    Defs,
    Use,
    Rect,
    Circle,
    Ellipse,
    Line,
    Polyline,
    Polygon,
    Path,
    Text,
    ClipPath,
    LinearGradient,
    RadialGradient,
    Stop,
}

impl Tag {
    fn of(name: &str) -> Option<Tag> {
        Some(match name {
            "svg" => Tag::Svg,
            "g" => Tag::G,
            "defs" => Tag::Defs,
            "use" => Tag::Use,
            "rect" => Tag::Rect,
            "circle" => Tag::Circle,
            "ellipse" => Tag::Ellipse,
            "line" => Tag::Line,
            "polyline" => Tag::Polyline,
            "polygon" => Tag::Polygon,
            "path" => Tag::Path,
            "text" => Tag::Text,
            "clipPath" => Tag::ClipPath,
            "linearGradient" => Tag::LinearGradient,
            "radialGradient" => Tag::RadialGradient,
            "stop" => Tag::Stop,
            _ => return None,
        })
    }

    /// Attributes that are not presentation properties and that this element understands.
    fn own_attrs(self) -> &'static [&'static str] {
        match self {
            Tag::Svg => &["width", "height", "viewBox", "preserveAspectRatio", "version", "baseProfile", "x", "y"],
            Tag::G | Tag::Defs => &[],
            Tag::Use => &["href", "x", "y", "width", "height"],
            Tag::Rect => &["x", "y", "width", "height", "rx", "ry"],
            Tag::Circle => &["cx", "cy", "r"],
            Tag::Ellipse => &["cx", "cy", "rx", "ry"],
            Tag::Line => &["x1", "y1", "x2", "y2"],
            Tag::Polyline | Tag::Polygon => &["points"],
            Tag::Path => &["d"],
            Tag::Text => &["x", "y"],
            Tag::ClipPath => &["clipPathUnits"],
            Tag::LinearGradient => &["x1", "y1", "x2", "y2", "gradientUnits", "gradientTransform", "spreadMethod", "href"],
            Tag::RadialGradient => &["cx", "cy", "r", "fx", "fy", "fr", "gradientUnits", "gradientTransform", "spreadMethod", "href"],
            Tag::Stop => &["offset"],
        }
    }

    fn has_transform(self) -> bool {
        !matches!(self, Tag::Svg | Tag::Defs | Tag::LinearGradient | Tag::RadialGradient | Tag::Stop)
    }
}

/// What a gradient element makes of the paints that name it.
enum GradPaint {
    /// No stops, or a box with no size: the paint is `none`.
    None,
    /// One stop, or a degenerate geometry: a plain colour.
    Solid([f64; 3]),
    Grad { grad: Arc<Gradient>, bbox_units: bool, transform: Matrix },
}

enum Kind {
    Group,
    Defs,
    Use { target: String, x: f64, y: f64 },
    Path(Arc<[Seg]>),
    Text { x: f64, y: f64, text: Arc<str> },
    /// A `clipPath`: its one shape in the clipPath's own user space (the shape's transform applied).
    Clip { segs: Arc<[Seg]>, even_odd: bool },
    /// A `linearGradient` or `radialGradient`.
    Gradient(GradPaint),
}

struct Node {
    name: &'static str,
    line: u32,
    id: Option<String>,
    kind: Kind,
    matrix: Matrix,
    props: Props,
    children: Vec<Node>,
}

/// Largest entry, in magnitude, of the matrix from a gradient's space to its item's user space. With the box
/// mapping and the item's matrix (each within 32767) the page matrix stays far inside what PDF readers take.
const MAX_GRADIENT_ENTRY: f64 = 1e6;

#[derive(Default)]
struct Pass1 {
    segments: usize,
    /// The size of the root `viewBox`: what a percentage in a user-space gradient is a fraction of.
    viewport: (f64, f64),
    ids: HashMap<String, u32>,
    /// The `defs` found below a drawing element. They are never drawn, so they are kept out of their parent's
    /// children (which every visit of the parent walks) and only supply ids.
    defs: Vec<Node>,
}

fn err_at(line: u32, msg: impl std::fmt::Display) -> String {
    format!("line {line}: {msg}")
}

fn attr<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// A length attribute in user units (px), `default` when absent.
fn length(el: &Element, name: &str, default: f64) -> Result<f64, String> {
    match attr(el, name) {
        None => Ok(default),
        Some(v) => value::parse_length(v).map_err(|e| err_at(el.line, format!("<{}> {name}: {e}", el.name))),
    }
}

fn coord_ok(v: f64) -> bool {
    v.is_finite() && v.abs() <= f64::from(MAX_COORD)
}

fn segs_ok(segs: &[Seg]) -> bool {
    segs.iter().all(|s| match *s {
        Seg::Move(x, y) | Seg::Line(x, y) => coord_ok(x) && coord_ok(y),
        Seg::Cubic(a, b, c, d, e, f) => [a, b, c, d, e, f].iter().all(|&v| coord_ok(v)),
        Seg::Close => true,
    })
}

/// A rounded rectangle (`rx` and `ry` already clamped); square corners when both are zero.
fn rect_segs(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<Seg> {
    if rx <= 0.0 || ry <= 0.0 {
        return vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close];
    }
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let (r, b) = (x + w, y + h);
    let mut s = vec![Seg::Move(x + rx, y)];
    let mut at = (x + rx, y);
    let mut line = |s: &mut Vec<Seg>, px: f64, py: f64| {
        if (px, py) != at {
            s.push(Seg::Line(px, py));
            at = (px, py);
        }
    };
    line(&mut s, r - rx, y);
    s.push(Seg::Cubic(r - rx + kx, y, r, y + ry - ky, r, y + ry));
    line(&mut s, r, b - ry);
    s.push(Seg::Cubic(r, b - ry + ky, r - rx + kx, b, r - rx, b));
    line(&mut s, x + rx, b);
    s.push(Seg::Cubic(x + rx - kx, b, x, b - ry + ky, x, b - ry));
    line(&mut s, x, y + ry);
    s.push(Seg::Cubic(x, y + ry - ky, x + rx - kx, y, x + rx, y));
    s.push(Seg::Close);
    s
}

fn ellipse_segs(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<Seg> {
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    vec![
        Seg::Move(cx + rx, cy),
        Seg::Cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        Seg::Cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        Seg::Cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        Seg::Cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        Seg::Close,
    ]
}

/// The path of a shape element; empty when the element renders nothing (a zero size, no data).
fn shape_segs(tag: Tag, el: &Element, left: usize) -> Result<Vec<Seg>, String> {
    let at = |m: String| err_at(el.line, format!("<{}> {m}", el.name));
    let len = |n: &str| length(el, n, 0.0);
    let size = |n: &str| -> Result<f64, String> {
        let v = len(n)?;
        if v < 0.0 {
            return Err(at(format!("{n}: must not be negative, got {v}")));
        }
        Ok(v)
    };
    Ok(match tag {
        Tag::Rect => {
            let (x, y, w, h) = (len("x")?, len("y")?, size("width")?, size("height")?);
            if w == 0.0 || h == 0.0 {
                return Ok(Vec::new());
            }
            let (rx, ry) = match (attr(el, "rx"), attr(el, "ry")) {
                (None, None) => (0.0, 0.0),
                (Some(_), None) => (size("rx")?, size("rx")?),
                (None, Some(_)) => (size("ry")?, size("ry")?),
                (Some(_), Some(_)) => (size("rx")?, size("ry")?),
            };
            rect_segs(x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0))
        }
        Tag::Circle => {
            let r = size("r")?;
            if r == 0.0 {
                return Ok(Vec::new());
            }
            ellipse_segs(len("cx")?, len("cy")?, r, r)
        }
        Tag::Ellipse => {
            let (rx, ry) = (size("rx")?, size("ry")?);
            if rx == 0.0 || ry == 0.0 {
                return Ok(Vec::new());
            }
            ellipse_segs(len("cx")?, len("cy")?, rx, ry)
        }
        Tag::Line => vec![Seg::Move(len("x1")?, len("y1")?), Seg::Line(len("x2")?, len("y2")?)],
        Tag::Polyline | Tag::Polygon => {
            let Some(v) = attr(el, "points") else { return Ok(Vec::new()) };
            let n = value::parse_numbers(v).map_err(|e| at(format!("points: {e}")))?;
            if n.len() % 2 != 0 {
                return Err(at(format!("points: an odd number of coordinates ({})", n.len())));
            }
            if n.len() / 2 + 1 > left {
                return Err(at(format!("points: more than {MAX_SVG_SEGMENTS} path segments")));
            }
            if n.len() < 4 {
                return Ok(Vec::new());
            }
            let mut s: Vec<Seg> = n
                .chunks_exact(2)
                .enumerate()
                .map(|(i, p)| if i == 0 { Seg::Move(p[0], p[1]) } else { Seg::Line(p[0], p[1]) })
                .collect();
            if tag == Tag::Polygon {
                s.push(Seg::Close);
            }
            s
        }
        Tag::Path => match attr(el, "d") {
            None => Vec::new(),
            Some(d) => path::parse(d, left).map_err(|e| at(format!("d: {e}")))?,
        },
        _ => Vec::new(),
    })
}

/// Character data of a `text` element, white space as a browser does by default (`xml:space="preserve"`
/// keeps runs of spaces, and in both newlines and tabs are spaces).
fn text_content(el: &Element) -> Result<String, String> {
    let mut raw = String::new();
    for c in &el.children {
        match c {
            Child::Text(t) => raw.push_str(t),
            Child::Element(e) => return Err(unexpected(el, e)),
        }
    }
    let spaced: String = raw.chars().map(|c| if matches!(c, '\n' | '\t' | '\r') { ' ' } else { c }).collect();
    if attr(el, "xml:space") == Some("preserve") {
        return Ok(spaced);
    }
    Ok(spaced.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
}

/// The error for an element child that is not allowed: unknown names are "unsupported", known ones misplaced.
fn unexpected(parent: &Element, child: &Element) -> String {
    if Tag::of(&child.name).is_none() {
        unsupported_element(child)
    } else {
        err_at(child.line, format!("<{}> may not appear inside <{}>", child.name, parent.name))
    }
}

fn unsupported_element(el: &Element) -> String {
    let hint = match el.name.as_str() {
        "style" => " (style sheets and CSS selectors are not supported)",
        "svg" => " (a nested svg is not supported)",
        "pattern" => " (paint servers other than gradients are not supported)",
        "mask" | "filter" | "marker" | "symbol" | "image" => "",
        _ => "",
    };
    err_at(el.line, format!("unsupported element <{}>{hint}", el.name))
}

/// `clip-path`: `none`, or `url(#id)` (quotes allowed) naming an element of this file.
fn parse_clip_ref(v: &str) -> Result<Option<String>, String> {
    if v == "none" {
        return Ok(None);
    }
    let inner = v
        .strip_prefix("url(")
        .and_then(|r| r.strip_suffix(')'))
        .map(|s| {
            let s = s.trim();
            match s.as_bytes() {
                [q @ (b'"' | b'\''), .., e] if q == e => s[1..s.len() - 1].trim(),
                _ => s,
            }
        });
    match inner.and_then(|s| s.strip_prefix('#')) {
        Some(id) if !id.is_empty() => Ok(Some(id.to_string())),
        _ => Err(format!("\"{v}\": expected none or url(#id) naming a clipPath of this file")),
    }
}

/// Reads the attributes of one element: its presentation properties (attributes first, then `style`), its
/// transform and its id.
fn read_attrs(el: &Element, tag: Tag, name: &str) -> Result<(Props, Matrix, Option<String>), String> {
    let here = |m: String| err_at(el.line, format!("<{name}> {m}"));
    let mut props = Props::default();
    let mut matrix = Matrix::IDENTITY;
    let mut id = None;
    let mut style = None;
    for (n, v) in &el.attrs {
        match n.as_str() {
            "id" => id = Some(v.clone()),
            "style" => style = Some(v.as_str()),
            "transform" if tag.has_transform() => {
                matrix = value::parse_transform(v).map_err(|e| here(format!("transform: {e}")))?;
            }
            "class" | "role" | "focusable" | "xml:space" => {}
            n if n.starts_with("data-") || n.starts_with("aria-") => {}
            n if tag.own_attrs().contains(&n) => {}
            n => match set_prop(&mut props, n, v).map_err(|e| here(format!("{n}: {e}")))? {
                Set::Done => {}
                Set::Unknown if n == "href" => {
                    return Err(here("href: a reference is supported only on <use>, as `#id`".to_string()));
                }
                Set::Unknown => return Err(here(format!("unsupported attribute `{n}`"))),
            },
        }
    }
    if let Some(s) = style {
        let decls = value::parse_style(s).map_err(|e| here(format!("style: {e}")))?;
        for (n, v) in decls {
            match set_prop(&mut props, &n, &v).map_err(|e| here(format!("style `{n}`: {e}")))? {
                Set::Done => {}
                Set::Unknown => return Err(here(format!("unsupported property `{n}` in style"))),
            }
        }
    }
    Ok((props, matrix, id))
}

/// `segs` mapped through `m`.
fn map_segs(segs: &[Seg], m: &Matrix) -> Vec<Seg> {
    let m = *m;
    segs.iter()
        .map(|s| match *s {
            Seg::Move(x, y) => {
                let (x, y) = m.apply(x, y);
                Seg::Move(x, y)
            }
            Seg::Line(x, y) => {
                let (x, y) = m.apply(x, y);
                Seg::Line(x, y)
            }
            Seg::Cubic(a, b, c, d, e, f) => {
                let (a, b) = m.apply(a, b);
                let (c, d) = m.apply(c, d);
                let (e, f) = m.apply(e, f);
                Seg::Cubic(a, b, c, d, e, f)
            }
            Seg::Close => Seg::Close,
        })
        .collect()
}

/// The one shape of a `clipPath`: its path in the clipPath's user space and its own `clip-rule`. A shape that
/// renders nothing (a zero size, `display: none`, a singular transform) gives an empty path.
fn clip_shape(parent: &Element, el: &Element, p: &mut Pass1) -> Result<(Vec<Seg>, Option<bool>), String> {
    let at = |m: String| err_at(el.line, format!("<{}> {m}", el.name));
    let tag = match Tag::of(&el.name) {
        Some(t @ (Tag::Rect | Tag::Circle | Tag::Ellipse | Tag::Line | Tag::Polyline | Tag::Polygon | Tag::Path)) => t,
        Some(Tag::Text) => return Err(at("inside a <clipPath> is not supported (a clip is made of shapes)".to_string())),
        Some(Tag::Use) => return Err(at("inside a <clipPath> is not supported (write the shape in the clipPath)".to_string())),
        Some(_) => return Err(unexpected(parent, el)),
        None => return Err(unsupported_element(el)),
    };
    let (props, matrix, id) = read_attrs(el, tag, &el.name)?;
    if id.is_some() {
        return Err(at("id: an id on the shape of a clipPath is not supported (put it on the clipPath)".to_string()));
    }
    if matches!(props.clip_path, Some(Some(_))) {
        return Err(at("clip-path: a shape of a clipPath cannot itself be clipped".to_string()));
    }
    for c in &el.children {
        match c {
            Child::Element(e) => return Err(unexpected(el, e)),
            Child::Text(t) if t.trim().is_empty() => {}
            Child::Text(_) => return Err(at("contains character data".to_string())),
        }
    }
    let left = MAX_SVG_SEGMENTS.saturating_sub(p.segments);
    let mut segs = shape_segs(tag, el, left)?;
    if segs.len() > left {
        return Err(at(format!("brings the path segments past {MAX_SVG_SEGMENTS}")));
    }
    p.segments += segs.len();
    if !segs_ok(&segs) {
        return Err(at(format!("a coordinate is out of range (at most {MAX_COORD} in magnitude)")));
    }
    if props.display_none || matrix.a * matrix.d - matrix.b * matrix.c == 0.0 {
        segs.clear();
    } else if matrix != Matrix::IDENTITY {
        segs = map_segs(&segs, &matrix);
        if !segs_ok(&segs) {
            return Err(at(format!("transform: a coordinate is out of range (at most {MAX_COORD} in magnitude)")));
        }
    }
    Ok((segs, props.clip_rule))
}

/// A gradient coordinate as written: a number, or a percentage (kept as a fraction).
#[derive(Clone, Copy)]
enum Coord {
    Num(f64),
    Pct(f64),
}

fn coord(el: &Element, name: &str, default: Coord) -> Result<Coord, String> {
    let Some(v) = attr(el, name) else { return Ok(default) };
    let at = |m: String| err_at(el.line, format!("<{}> {name}: {m}", el.name));
    let t = v.trim();
    match t.strip_suffix('%') {
        Some(p) => Ok(Coord::Pct(value::parse_number(p).map_err(at)? / 100.0)),
        None => Ok(Coord::Num(value::parse_length(t).map_err(at)?)),
    }
}

/// The value of a coordinate. A percentage is a fraction of the shape's box in bounding-box units, and of the
/// root viewport (the `viewBox`: its width for x, its height for y, `sqrt((w² + h²) / 2)` for a radius) in
/// user-space units. The result is rounded as it is written, so what is compared is what is drawn.
fn resolve(el: &Element, name: &str, c: Coord, bbox_units: bool, viewport: (f64, f64)) -> Result<f64, String> {
    let v = match c {
        Coord::Num(v) => v,
        Coord::Pct(f) if bbox_units => f,
        Coord::Pct(f) => {
            let (w, h) = viewport;
            f * match name {
                "x1" | "x2" | "cx" | "fx" => w,
                "y1" | "y2" | "cy" | "fy" => h,
                _ => ((w * w + h * h) / 2.0).sqrt(),
            }
        }
    };
    if !coord_ok(v) {
        return Err(err_at(el.line, format!("<{}> {name}: out of range (at most {MAX_COORD} in magnitude)", el.name)));
    }
    Ok(emit::cm_round(v))
}

/// Equal offsets are this far apart in the PDF function, which needs its bounds strictly increasing.
const STOP_EPS: f64 = 1e-5;

/// The stops of a gradient with at least one, padded to cover 0 to 1, with every interior offset strictly
/// between its neighbours.
fn finish_stops(raw: &[Stop]) -> Vec<Stop> {
    let mut s = raw.to_vec();
    if s[0].offset > 0.0 {
        s.insert(0, Stop { offset: 0.0, rgb: s[0].rgb });
    } else {
        s[0].offset = 0.0;
    }
    let last = s[s.len() - 1];
    if last.offset < 1.0 {
        s.push(Stop { offset: 1.0, rgb: last.rgb });
    } else {
        let n = s.len();
        s[n - 1].offset = 1.0;
    }
    let n = s.len();
    for i in 1..n - 1 {
        s[i].offset = s[i].offset.max(s[i - 1].offset + STOP_EPS);
    }
    for i in (1..n - 1).rev() {
        s[i].offset = s[i].offset.min(s[i + 1].offset - STOP_EPS);
    }
    s
}

/// Most stops one gradient may have.
const MAX_STOPS: usize = 256;

fn stop(el: &Element, prev: f64) -> Result<Stop, String> {
    let at = |m: String| err_at(el.line, format!("<stop> {m}"));
    let (props, _, id) = read_attrs(el, Tag::Stop, "stop")?;
    if id.is_some() {
        return Err(at("id: an id on a stop is not supported".to_string()));
    }
    for c in &el.children {
        match c {
            Child::Element(e) => return Err(unexpected(el, e)),
            Child::Text(t) if t.trim().is_empty() => {}
            Child::Text(_) => return Err(at("contains character data".to_string())),
        }
    }
    let offset = match attr(el, "offset") {
        None => 0.0,
        Some(v) => {
            let t = v.trim();
            match t.strip_suffix('%') {
                Some(p) => value::parse_number(p).map(|n| n / 100.0),
                None => value::parse_number(t),
            }
            .map_err(|e| at(format!("offset: {e}")))?
        }
    };
    if props.stop_opacity.is_some_and(|o| o < 1.0) {
        return Err(at("stop-opacity below 1 needs a soft mask, which is not supported".to_string()));
    }
    let rgb = match props.stop_color {
        None => [0.0; 3],
        Some(Paint::Rgb(r, g, b)) => [r, g, b],
        Some(Paint::CurrentColor) => return Err(at("stop-color: currentColor is not supported".to_string())),
        Some(Paint::None) => return Err(at("stop-color: none is not a colour".to_string())),
        Some(Paint::Url(_)) => return Err(at("stop-color: a paint server is not a colour".to_string())),
    };
    Ok(Stop { offset: offset.clamp(0.0, 1.0).max(prev), rgb })
}

/// A `linearGradient` or `radialGradient`: what a paint that names it becomes.
fn gradient(el: &Element, tag: Tag, viewport: (f64, f64)) -> Result<GradPaint, String> {
    let at = |m: String| err_at(el.line, format!("<{}> {m}", el.name));
    if attr(el, "href").is_some() {
        return Err(at("href: inheriting stops or attributes from another gradient is not supported".to_string()));
    }
    if attr(el, "fr").is_some() {
        return Err(at("fr: a focal radius is not supported".to_string()));
    }
    match attr(el, "spreadMethod").map(str::trim) {
        None | Some("pad") => {}
        Some(o) => return Err(at(format!("spreadMethod: only \"pad\" is supported, got \"{o}\""))),
    }
    let bbox_units = match attr(el, "gradientUnits").map(str::trim) {
        None | Some("objectBoundingBox") => true,
        Some("userSpaceOnUse") => false,
        Some(o) => return Err(at(format!("gradientUnits: expected objectBoundingBox or userSpaceOnUse, got \"{o}\""))),
    };
    let transform = match attr(el, "gradientTransform") {
        None => Matrix::IDENTITY,
        Some(v) => value::parse_transform(v).map_err(|e| at(format!("gradientTransform: {e}")))?,
    };
    let mut raw: Vec<Stop> = Vec::new();
    for c in &el.children {
        match c {
            Child::Element(e) if e.name == "stop" => {
                if raw.len() == MAX_STOPS {
                    return Err(err_at(e.line, format!("<{}> has more than {MAX_STOPS} stops", el.name)));
                }
                raw.push(stop(e, raw.last().map_or(0.0, |s| s.offset))?);
            }
            Child::Element(e) => return Err(unexpected(el, e)),
            Child::Text(t) if t.trim().is_empty() => {}
            Child::Text(_) => return Err(at("contains character data".to_string())),
        }
    }
    let Some(last) = raw.last().copied() else { return Ok(GradPaint::None) };
    let num = |n: &str, d: Coord| -> Result<f64, String> { resolve(el, n, coord(el, n, d)?, bbox_units, viewport) };
    let half = Coord::Pct(0.5);
    let geom = if tag == Tag::LinearGradient {
        let (x1, y1) = (num("x1", Coord::Num(0.0))?, num("y1", Coord::Num(0.0))?);
        let (x2, y2) = (num("x2", Coord::Pct(1.0))?, num("y2", Coord::Num(0.0))?);
        if (x1, y1) == (x2, y2) {
            return Ok(GradPaint::Solid(last.rgb));
        }
        Geom::Linear { x1, y1, x2, y2 }
    } else {
        let (cx, cy, r) = (num("cx", half)?, num("cy", half)?, num("r", half)?);
        if r < 0.0 {
            return Err(at(format!("r: must not be negative, got {r}")));
        }
        let fx = if attr(el, "fx").is_some() { num("fx", half)? } else { cx };
        let fy = if attr(el, "fy").is_some() { num("fy", half)? } else { cy };
        if r == 0.0 {
            return Ok(GradPaint::Solid(last.rgb));
        }
        if (fx - cx).hypot(fy - cy) >= r {
            return Err(at("fx and fy: the focal point must be inside the circle (SVG 1.1 would move it onto the circle, which PDF cannot pad: it leaves part of the plane unpainted)".to_string()));
        }
        Geom::Radial { cx, cy, r, fx, fy }
    };
    if raw.len() == 1 {
        return Ok(GradPaint::Solid(last.rgb));
    }
    Ok(GradPaint::Grad { grad: Arc::new(Gradient { geom, stops: finish_stops(&raw) }), bbox_units, transform })
}

fn analyze(el: &Element, root: bool, p: &mut Pass1) -> Result<Node, String> {
    let tag = match Tag::of(&el.name) {
        Some(Tag::Svg) if !root => return Err(unsupported_element(el)),
        Some(t) => t,
        None => return Err(unsupported_element(el)),
    };
    let name: &'static str = match tag {
        Tag::Svg => "svg",
        Tag::G => "g",
        Tag::Defs => "defs",
        Tag::Use => "use",
        Tag::Rect => "rect",
        Tag::Circle => "circle",
        Tag::Ellipse => "ellipse",
        Tag::Line => "line",
        Tag::Polyline => "polyline",
        Tag::Polygon => "polygon",
        Tag::Path => "path",
        Tag::Text => "text",
        Tag::ClipPath => "clipPath",
        Tag::LinearGradient => "linearGradient",
        Tag::RadialGradient => "radialGradient",
        Tag::Stop => "stop",
    };
    let line = el.line;
    let here = |m: String| err_at(line, format!("<{name}> {m}"));

    let (props, matrix, id) = read_attrs(el, tag, name)?;
    if let Some(id) = &id {
        if let Some(first) = p.ids.insert(id.clone(), line) {
            return Err(here(format!("duplicate id \"{id}\" (first used on line {first})")));
        }
    }
    if tag != Tag::ClipPath && props.clip_rule.is_some() {
        return Err(here("clip-rule applies only to a <clipPath> and its shape".to_string()));
    }
    if !matches!(tag, Tag::Stop) && (props.stop_color.is_some() || props.stop_opacity.is_some()) {
        return Err(here("stop-color and stop-opacity apply only to a <stop>".to_string()));
    }

    let mut children = Vec::new();
    let kind = match tag {
        Tag::Svg | Tag::G | Tag::Defs => {
            for c in &el.children {
                match c {
                    Child::Element(e) => {
                        let n = analyze(e, false, p)?;
                        if tag != Tag::Defs && matches!(n.kind, Kind::Defs | Kind::Clip { .. } | Kind::Gradient(_)) {
                            p.defs.push(n);
                        } else {
                            children.push(n);
                        }
                    }
                    Child::Text(t) if t.trim().is_empty() => {}
                    Child::Text(_) => return Err(here("contains character data".to_string())),
                }
            }
            if tag == Tag::Defs {
                Kind::Defs
            } else {
                Kind::Group
            }
        }
        Tag::ClipPath => {
            if let Some(u) = attr(el, "clipPathUnits") {
                if u.trim() != "userSpaceOnUse" {
                    return Err(here(format!("clipPathUnits: only \"userSpaceOnUse\" is supported, got \"{}\" (objectBoundingBox needs the bounding box of the clipped element)", u.trim())));
                }
            }
            if matches!(props.clip_path, Some(Some(_))) {
                return Err(here("clip-path: a clipPath cannot itself be clipped (nested clip paths are not supported)".to_string()));
            }
            let mut shape = None;
            for c in &el.children {
                match c {
                    Child::Element(e) => {
                        if shape.is_some() {
                            return Err(err_at(e.line, "<clipPath> holds more than one shape, and a union of shapes is not supported (one path with several subpaths is one shape)"));
                        }
                        shape = Some(clip_shape(el, e, p)?);
                    }
                    Child::Text(t) if t.trim().is_empty() => {}
                    Child::Text(_) => return Err(here("contains character data".to_string())),
                }
            }
            let (segs, rule) = shape.unwrap_or_default();
            Kind::Clip { segs: Arc::from(segs), even_odd: rule.or(props.clip_rule).unwrap_or(false) }
        }
        Tag::LinearGradient | Tag::RadialGradient => Kind::Gradient(gradient(el, tag, p.viewport)?),
        Tag::Stop => return Err(here("is allowed only inside a <linearGradient> or a <radialGradient>".to_string())),
        Tag::Text => {
            let text = text_content(el)?;
            let (x, y) = (length(el, "x", 0.0)?, length(el, "y", 0.0)?);
            Kind::Text { x, y, text: Arc::from(text) }
        }
        _ => {
            for c in &el.children {
                match c {
                    Child::Element(e) => return Err(unexpected(el, e)),
                    Child::Text(t) if t.trim().is_empty() => {}
                    Child::Text(_) => return Err(here("contains character data".to_string())),
                }
            }
            if tag == Tag::Use {
                let Some(href) = attr(el, "href") else {
                    return Err(here("needs href=\"#id\"".to_string()));
                };
                let target = match href.strip_prefix('#') {
                    Some(t) if !t.is_empty() => t.to_string(),
                    _ => return Err(here(format!("href \"{href}\": only a reference to an element of this file (`#id`) is supported"))),
                };
                Kind::Use { target, x: length(el, "x", 0.0)?, y: length(el, "y", 0.0)? }
            } else {
                let left = MAX_SVG_SEGMENTS.saturating_sub(p.segments);
                let segs = shape_segs(tag, el, left)?;
                if segs.len() > left {
                    return Err(here(format!("brings the path segments past {MAX_SVG_SEGMENTS}")));
                }
                p.segments += segs.len();
                if !segs_ok(&segs) {
                    return Err(here(format!("a coordinate is out of range (at most {MAX_COORD} in magnitude)")));
                }
                Kind::Path(Arc::from(segs))
            }
        }
    };
    Ok(Node { name, line, id, kind, matrix, props, children })
}

// ---- pass 2: nodes into items -----------------------------------------------------------------------------

struct Expand<'a> {
    ids: HashMap<&'a str, &'a Node>,
    items: Vec<Item>,
    elements: usize,
    segments: usize,
    /// Segments of the clip regions held, which are in `segments` too.
    clip_segments: usize,
    /// Bytes of text drawn so far, after `use` expansion.
    text_bytes: usize,
    /// The nodes being visited, outermost first (a `use` appears below the nodes it expands from).
    stack: Vec<&'a Node>,
    /// The clips in force for the element being visited, outermost first.
    clips: Vec<Arc<Clip>>,
}

fn index<'a>(n: &'a Node, map: &mut HashMap<&'a str, &'a Node>) {
    if let Some(id) = &n.id {
        map.insert(id.as_str(), n);
    }
    for c in &n.children {
        index(c, map);
    }
}

fn q(v: f64) -> u16 {
    (v.clamp(0.0, 1.0) * f64::from(OPAQUE)).round() as u16
}

/// The exact bounding box `[x0, y0, x1, y1]` of a path, curve extrema included; `None` for no points.
fn path_bbox(segs: &[Seg]) -> Option<[f64; 4]> {
    fn cubic(p: [f64; 4], t: f64) -> f64 {
        let u = 1.0 - t;
        u * u * u * p[0] + 3.0 * u * u * t * p[1] + 3.0 * u * t * t * p[2] + t * t * t * p[3]
    }
    /// The `t` in `(0, 1)` where one axis of a cubic has a zero derivative.
    fn extrema(p: [f64; 4]) -> Vec<f64> {
        let a = -p[0] + 3.0 * p[1] - 3.0 * p[2] + p[3];
        let b = 2.0 * (p[0] - 2.0 * p[1] + p[2]);
        let c = p[1] - p[0];
        let mut out = Vec::new();
        // `a` is rounding noise for a quadratic that was written as a cubic: it is judged against the other terms.
        if a.abs() <= 1e-9 * b.abs().max(c.abs()) {
            if b != 0.0 {
                out.push(-c / b);
            }
        } else {
            let d = b * b - 4.0 * a * c;
            if d >= 0.0 {
                // The stable form: no cancellation between `-b` and the root of the discriminant.
                let q = -0.5 * (b + b.signum() * d.sqrt());
                out.push(q / a);
                if q != 0.0 {
                    out.push(c / q);
                }
            }
        }
        out.retain(|t| *t > 0.0 && *t < 1.0);
        out
    }
    let mut bb: Option<[f64; 4]> = None;
    let mut add = |x: f64, y: f64| {
        let r = bb.get_or_insert([x, y, x, y]);
        r[0] = r[0].min(x);
        r[1] = r[1].min(y);
        r[2] = r[2].max(x);
        r[3] = r[3].max(y);
    };
    let (mut cur, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for s in segs {
        match *s {
            Seg::Move(x, y) => {
                add(x, y);
                cur = (x, y);
                start = cur;
            }
            Seg::Line(x, y) => {
                add(x, y);
                cur = (x, y);
            }
            Seg::Cubic(x1, y1, x2, y2, x3, y3) => {
                let (px, py) = ([cur.0, x1, x2, x3], [cur.1, y1, y2, y3]);
                add(x3, y3);
                for t in extrema(px).into_iter().chain(extrema(py)) {
                    add(cubic(px, t), cubic(py, t));
                }
                cur = (x3, y3);
            }
            Seg::Close => cur = start,
        }
    }
    bb
}

impl<'a> Expand<'a> {
    fn visit(&mut self, node: &'a Node, parent: &Style, m: Matrix, depth: usize) -> Result<(), String> {
        let here = |msg: String| err_at(node.line, format!("<{}> {msg}", node.name));
        if depth > MAX_SVG_DEPTH {
            return Err(here(format!("is nested deeper than {MAX_SVG_DEPTH} levels (use expansion included)")));
        }
        self.elements += 1;
        if self.elements > MAX_SVG_ELEMENTS {
            return Err(here(format!("brings the document past {MAX_SVG_ELEMENTS} elements after use expansion")));
        }
        if node.props.display_none {
            return Ok(());
        }
        let mut m = m.mul(node.matrix);
        if let Kind::Use { x, y, .. } = node.kind {
            m = m.mul(Matrix { e: x, f: y, ..Matrix::IDENTITY });
        }
        let det = m.a * m.d - m.b * m.c;
        if ![m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|v| v.is_finite()) || !det.is_finite() {
            return Err(here("transform: result out of range".to_string()));
        }
        if det == 0.0 {
            return Ok(()); // SVG: an element with a singular transform is not rendered
        }
        let style = node.props.apply(parent);
        let clipped = self.push_clip(node, m, &here)?;
        self.stack.push(node);
        let r = self.element(node, &style, m, depth, &here);
        self.stack.pop();
        if clipped {
            self.clips.pop();
        }
        r
    }

    /// Puts the clip of `node` (its `clip-path`) in force for the node and its subtree. `m` is the node's
    /// transform to the root user space, a `use`'s `x` and `y` included (SVG's generated `g` has them), which
    /// is the user space a `clipPath` is read in.
    fn push_clip(&mut self, node: &Node, m: Matrix, here: &dyn Fn(String) -> String) -> Result<bool, String> {
        let Some(Some(id)) = &node.props.clip_path else { return Ok(false) };
        let Some(&target) = self.ids.get(id.as_str()) else {
            return Err(here(format!("clip-path: \"#{id}\" names no element")));
        };
        let Kind::Clip { segs, even_odd } = &target.kind else {
            return Err(here(format!("clip-path: \"#{id}\" names a <{}>, not a clipPath", target.name)));
        };
        self.segments += segs.len();
        if self.segments > MAX_SVG_SEGMENTS {
            return Err(here(format!("clip-path: brings the path segments after use expansion past {MAX_SVG_SEGMENTS}")));
        }
        let cm = m.mul(target.matrix);
        let region = if segs.is_empty() || cm.a * cm.d - cm.b * cm.c == 0.0 {
            Vec::new()
        } else {
            let mapped = map_segs(segs, &cm);
            if !segs_ok(&mapped) {
                return Err(here(format!("clip-path: a coordinate of the clip is out of range (at most {MAX_COORD} in magnitude) in this user space")));
            }
            mapped
        };
        self.clip_segments += region.len();
        self.clips.push(Arc::new(Clip { segs: region, even_odd: *even_odd }));
        Ok(true)
    }

    fn element(&mut self, node: &'a Node, style: &Style, m: Matrix, depth: usize, here: &dyn Fn(String) -> String) -> Result<(), String> {
        let group_opacity = node.props.opacity.is_some_and(|o| o < 1.0);
        match &node.kind {
            Kind::Defs | Kind::Clip { .. } | Kind::Gradient(_) => {}
            Kind::Group => {
                if group_opacity {
                    return Err(here("opacity below 1 on a group needs a transparency group, which is not supported (put fill-opacity or stroke-opacity on the shapes)".to_string()));
                }
                for c in &node.children {
                    self.visit(c, style, m, depth + 1)?;
                }
            }
            Kind::Use { target, .. } => {
                if group_opacity {
                    return Err(here("opacity below 1 on a use needs a transparency group, which is not supported".to_string()));
                }
                let Some(&t) = self.ids.get(target.as_str()) else {
                    return Err(here(format!("href \"#{target}\" names no element")));
                };
                if self.stack.iter().any(|n| std::ptr::eq(*n, t)) {
                    return Err(here(format!("href \"#{target}\" refers to an element that contains this use (a cycle)")));
                }
                if matches!(t.kind, Kind::Defs | Kind::Clip { .. } | Kind::Gradient(_)) || t.name == "svg" {
                    return Err(here(format!("href \"#{target}\" names a <{}>, which cannot be used", t.name)));
                }
                self.visit(t, style, m, depth + 1)?;
            }
            Kind::Path(segs) => {
                self.segments += segs.len();
                if self.segments > MAX_SVG_SEGMENTS {
                    return Err(here(format!("brings the path segments after use expansion past {MAX_SVG_SEGMENTS}")));
                }
                if !segs.is_empty() {
                    self.paint(node, style, m, Shape::Path(segs.clone()), here)?;
                }
            }
            Kind::Text { x, y, text } => {
                if text.is_empty() || style.font_size == 0.0 || matches!(style.fill, Paint::None) {
                    return Ok(());
                }
                if !matches!(style.stroke, Paint::None) {
                    return Err(here("stroked text is not supported (set stroke=\"none\" on the text)".to_string()));
                }
                if emit::writes_zero(style.font_size) {
                    return Err(here(format!("font-size: {} is written as 0 (numbers have 4 decimals)", style.font_size)));
                }
                // Charged before the text is measured, so the work below is bounded by the budget however
                // often a `use` repeats one long text.
                self.text_bytes = self.text_bytes.saturating_add(text.len());
                if self.text_bytes > MAX_SVG_TEXT_BYTES {
                    return Err(here(format!("brings the text after use expansion past {MAX_SVG_TEXT_BYTES} bytes")));
                }
                let font = Font::of_family(style.family, style.bold, style.italic);
                let width = f64::from(font.text_width(text, style.font_size as f32));
                let x = x - width * [0.0, 0.5, 1.0][usize::from(style.anchor).min(2)];
                let shape = Shape::Text { font, size: style.font_size, x, y: *y, text: Arc::clone(text) };
                self.paint(node, style, m, shape, here)?;
            }
        }
        Ok(())
    }

    /// What `p` paints with on `shape`, or `None` when it paints nothing. A gradient becomes the matrix from its
    /// own space to the user space of the item, which needs the bounding box of the shape for bounding-box units.
    fn paint_fill(&self, p: &Paint, what: &str, style: &Style, shape: &Shape, here: &dyn Fn(String) -> String) -> Result<Option<Fill>, String> {
        let id = match p {
            Paint::None => return Ok(None),
            Paint::CurrentColor => return Ok(Some(Fill::Rgb(style.color))),
            Paint::Rgb(r, g, b) => return Ok(Some(Fill::Rgb([*r, *g, *b]))),
            Paint::Url(id) => id,
        };
        let Some(&target) = self.ids.get(&**id) else {
            return Err(here(format!("{what}: \"#{id}\" names no element")));
        };
        let Kind::Gradient(g) = &target.kind else {
            return Err(here(format!("{what}: \"#{id}\" names a <{}>, not a gradient", target.name)));
        };
        let (grad, bbox_units, transform) = match g {
            GradPaint::None => return Ok(None),
            GradPaint::Solid(c) => return Ok(Some(Fill::Rgb(*c))),
            GradPaint::Grad { grad, bbox_units, transform } => (grad, *bbox_units, *transform),
        };
        let Shape::Path(segs) = shape else {
            return Err(here(format!("{what}: a gradient on text is not supported (use a plain colour)")));
        };
        let local = if bbox_units {
            // A box with no width or height paints nothing (SVG).
            let Some([x0, y0, x1, y1]) = path_bbox(segs).filter(|b| b[2] > b[0] && b[3] > b[1]) else { return Ok(None) };
            Matrix { a: x1 - x0, b: 0.0, c: 0.0, d: y1 - y0, e: x0, f: y0 }.mul(transform)
        } else {
            transform
        };
        let det = local.a * local.d - local.b * local.c;
        let entries = [local.a, local.b, local.c, local.d, local.e, local.f];
        if !entries.iter().chain([&det]).all(|v| v.is_finite()) || entries.iter().any(|v| v.abs() > MAX_GRADIENT_ENTRY) {
            return Err(here(format!("{what}: the gradient's transform is out of range (an entry of its matrix is over {MAX_GRADIENT_ENTRY} in magnitude)")));
        }
        if det == 0.0 {
            return Ok(None); // a gradient that cannot be inverted paints nothing (SVG)
        }
        if emit::cm_singular(&local) {
            // So small that it is written as a point: everything lies beyond the end, which pad paints with the last stop.
            return Ok(Some(Fill::Rgb(grad.stops[grad.stops.len() - 1].rgb)));
        }
        Ok(Some(Fill::Gradient(Arc::clone(grad), Box::new(local))))
    }

    /// Resolves the paints of `style` and appends the item if it paints anything.
    fn paint(&mut self, node: &Node, style: &Style, m: Matrix, shape: Shape, here: &dyn Fn(String) -> String) -> Result<(), String> {
        // A clip with no area hides everything below it.
        if self.clips.iter().any(|c| c.segs.is_empty()) {
            return Ok(());
        }
        let is_text = matches!(shape, Shape::Text { .. });
        let fill = self.paint_fill(&style.fill, "fill", style, &shape, here)?;
        // The stroke is resolved even when it is not drawn, so a reference to nothing is never silent.
        let stroke_paint = self.paint_fill(&style.stroke, "stroke", style, &shape, here)?;
        let stroke_fill = if is_text || style.stroke_width <= 0.0 { None } else { stroke_paint };
        if fill.is_none() && stroke_fill.is_none() {
            return Ok(());
        }
        let (mut fo, mut so) = (style.fill_opacity, style.stroke_opacity);
        if let Some(o) = node.props.opacity.filter(|&o| o < 1.0) {
            match (fill.is_some(), stroke_fill.is_some()) {
                (true, true) => {
                    return Err(here("opacity below 1 on a shape that is both filled and stroked needs a transparency group, which is not supported (use fill-opacity and stroke-opacity)".to_string()));
                }
                (true, false) => fo *= o,
                _ => so *= o,
            }
        }
        let (fill_op, stroke_op) = (if fill.is_some() { q(fo) } else { OPAQUE }, if stroke_fill.is_some() { q(so) } else { OPAQUE });
        let stroke = stroke_fill.map(|paint| Stroke {
            paint,
            width: style.stroke_width,
            cap: style.cap,
            join: style.join,
            miter: style.miter,
            dash: style.dash.clone(),
            dash_offset: style.dash_offset,
        });
        let mut nums = vec![m.a, m.b, m.c, m.d, m.e, m.f];
        if let Some(s) = &stroke {
            nums.extend([s.width, s.miter, s.dash_offset]);
            nums.extend(s.dash.iter().copied());
        }
        if let Shape::Text { size, x, y, .. } = &shape {
            nums.extend([*size, *x, *y]);
        }
        if !nums.iter().all(|&v| coord_ok(v)) {
            return Err(here(format!("a number to write is out of range (at most {MAX_COORD} in magnitude): a transform, stroke width, dash or text position")));
        }
        if m != Matrix::IDENTITY && emit::cm_singular(&m) {
            return Err(here("transform: the matrix is singular once written (six significant digits per entry)".to_string()));
        }
        // Every item writes each clip in force, so the clips count as segments again.
        self.segments += self.clips.iter().map(|c| c.segs.len()).sum::<usize>();
        if self.segments > MAX_SVG_SEGMENTS {
            return Err(here(format!("brings the path segments after use expansion (clips included) past {MAX_SVG_SEGMENTS}")));
        }
        self.items.push(Item { matrix: m, fill, even_odd: style.even_odd, stroke, fill_op, stroke_op, shape, clips: self.clips.clone() });
        Ok(())
    }
}

// ---- the root ---------------------------------------------------------------------------------------------

/// `preserveAspectRatio`: the alignment fractions (`None` for `none`) and whether it is `slice`.
fn parse_par(v: &str) -> Result<(Option<(f64, f64)>, bool), String> {
    let mut it = v.split_whitespace();
    let mut first = it.next();
    if first == Some("defer") {
        first = it.next();
    }
    let Some(align) = first else { return Err("empty value".to_string()) };
    let slice = match (it.next(), it.next()) {
        (None, _) | (Some("meet"), None) => false,
        (Some("slice"), None) => true,
        _ => return Err(format!("\"{}\": expected an alignment and meet or slice", v.trim())),
    };
    if align == "none" {
        return Ok((None, slice));
    }
    let b = align.as_bytes();
    let frac = |s: &[u8]| match s {
        b"Min" => Some(0.0),
        b"Mid" => Some(0.5),
        b"Max" => Some(1.0),
        _ => None,
    };
    if b.len() == 8 && b[0] == b'x' && b[4] == b'Y' {
        if let (Some(x), Some(y)) = (frac(&b[1..4]), frac(&b[5..8])) {
            return Ok((Some((x, y)), slice));
        }
    }
    Err(format!("unknown alignment \"{align}\""))
}

struct Geometry {
    width: f64,
    height: f64,
    view_box: [f64; 4],
    align: Option<(f64, f64)>,
    slice: bool,
}

fn root_geometry(el: &Element) -> Result<Geometry, String> {
    let at = |n: &str, m: String| err_at(el.line, format!("<svg> {n}: {m}"));
    let side = |n: &str| -> Result<Option<f64>, String> {
        match attr(el, n) {
            None => Ok(None),
            Some(v) => {
                let px = value::parse_length(v).map_err(|e| at(n, e))?;
                if px <= 0.0 {
                    return Err(at(n, format!("must be positive, got \"{}\"", v.trim())));
                }
                Ok(Some(px))
            }
        }
    };
    let (w, h) = (side("width")?, side("height")?);
    let vb = match attr(el, "viewBox") {
        None => None,
        Some(v) => {
            let n = value::parse_numbers(v).map_err(|e| at("viewBox", e))?;
            match n[..] {
                [x, y, w, h] if w > 0.0 && h > 0.0 => Some([x, y, w, h]),
                [_, _, _, _] => return Err(at("viewBox", format!("width and height must be positive, got \"{}\"", v.trim()))),
                _ => return Err(at("viewBox", format!("needs 4 numbers, got \"{}\"", v.trim()))),
            }
        }
    };
    let (par_align, slice) = match attr(el, "preserveAspectRatio") {
        None => (Some((0.5, 0.5)), false),
        Some(v) => parse_par(v).map_err(|e| at("preserveAspectRatio", e))?,
    };
    let (wpx, hpx, view_box) = match (w, h, vb) {
        (Some(w), Some(h), None) => (w, h, [0.0, 0.0, w, h]),
        (Some(w), Some(h), Some(vb)) => (w, h, vb),
        (Some(w), None, Some(vb)) => (w, w * vb[3] / vb[2], vb),
        (None, Some(h), Some(vb)) => (h * vb[2] / vb[3], h, vb),
        (None, None, Some(vb)) => (vb[2], vb[3], vb),
        _ => {
            return Err(err_at(el.line, "<svg> needs a viewBox, or both a width and a height".to_string()));
        }
    };
    let (width, height) = (wpx * PX_PT, hpx * PX_PT);
    if !(MIN_SIDE_PT..=MAX_SIDE_PT).contains(&width) || !(MIN_SIDE_PT..=MAX_SIDE_PT).contains(&height) {
        return Err(err_at(el.line, format!("<svg> the size {width} x {height} pt is outside {MIN_SIDE_PT} to {MAX_SIDE_PT} pt")));
    }
    Ok(Geometry { width, height, view_box, align: par_align, slice })
}

pub(crate) fn build(root: &Element) -> Result<Doc, String> {
    let g = root_geometry(root)?;
    let mut pass1 = Pass1 { viewport: (g.view_box[2], g.view_box[3]), ..Pass1::default() };
    let tree = analyze(root, true, &mut pass1)?;
    let mut ex = Expand { ids: HashMap::new(), items: Vec::new(), elements: 0, segments: 0, clip_segments: 0, text_bytes: 0, stack: Vec::new(), clips: Vec::new() };
    index(&tree, &mut ex.ids);
    for d in &pass1.defs {
        index(d, &mut ex.ids);
    }
    ex.visit(&tree, &Style::default(), Matrix::IDENTITY, 1)?;
    // The list grew by doubling and the SVG is immutable from here, so what a document holds is what it needs.
    ex.items.shrink_to_fit();
    Ok(Doc {
        width: g.width,
        height: g.height,
        view_box: g.view_box,
        align: g.align,
        slice: g.slice,
        items: ex.items,
        elements: ex.elements,
        segments: ex.segments,
        clip_segments: ex.clip_segments,
    })
}

#[cfg(test)]
mod tests {
    use super::super::xml;
    use super::*;

    fn doc(s: &str) -> Result<Doc, String> {
        build(&xml::parse(s.as_bytes(), MAX_SVG_DEPTH, MAX_SVG_ELEMENTS)?)
    }

    fn ok(s: &str) -> Doc {
        doc(s).unwrap_or_else(|e| panic!("{e}\n{s}"))
    }

    fn svg(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">{body}</svg>"#)
    }

    fn bad(s: &str, want: &[&str]) {
        match doc(s) {
            Ok(_) => panic!("accepted: {s}"),
            Err(e) => {
                for w in want {
                    assert!(e.contains(w), "`{e}` lacks `{w}` for {s}");
                }
            }
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn root_size_and_view_box() {
        let d = ok(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/>"#);
        assert_eq!((d.width, d.height, d.view_box), (150.0, 75.0, [0.0, 0.0, 200.0, 100.0]));
        let d = ok(r#"<svg width="2in" height="1in" viewBox="0 0 10 5"/>"#);
        assert_eq!((d.width, d.height, d.view_box), (144.0, 72.0, [0.0, 0.0, 10.0, 5.0]));
        let d = ok(r#"<svg viewBox="10 20 40 30"/>"#);
        assert_eq!((d.width, d.height, d.view_box), (30.0, 22.5, [10.0, 20.0, 40.0, 30.0]));
        // One side with a viewBox: the other follows the aspect ratio.
        let d = ok(r#"<svg width="100pt" viewBox="0 0 40 20"/>"#);
        assert!(close(d.width, 100.0 * PX_PT * 4.0 / 3.0) && close(d.height, d.width / 2.0));
        let d = ok(r#"<svg height="10mm" viewBox="0,0,30,10"/>"#);
        assert!(close(d.height, 10.0 / 25.4 * 96.0 * 0.75) && close(d.width, d.height * 3.0));
        assert_eq!(ok(r#"<svg viewBox="0 0 1 1"/>"#).items.len(), 0);
    }

    #[test]
    fn root_size_rejects() {
        bad(r#"<svg/>"#, &["line 1", "viewBox"]);
        bad(r#"<svg width="10"/>"#, &["viewBox", "width and a height"]);
        bad(r#"<svg width="0" height="5"/>"#, &["width", "positive"]);
        bad(r#"<svg width="-3" height="5"/>"#, &["width"]);
        bad(r#"<svg width="50%" height="5"/>"#, &["width", "%"]);
        bad(r#"<svg width="5em" height="5"/>"#, &["width", "em"]);
        bad(r#"<svg viewBox="0 0 0 5"/>"#, &["viewBox", "positive"]);
        bad(r#"<svg viewBox="0 0 5"/>"#, &["viewBox", "4 numbers"]);
        bad(r#"<svg width="1e30" height="1e30"/>"#, &["outside"]);
        bad(r#"<svg width="1e-9" height="1e-9"/>"#, &["outside"]);
        bad(r#"<svg viewBox="0 0 10 10" transform="scale(2)"/>"#, &["transform", "unsupported"]);
    }

    #[test]
    fn preserve_aspect_ratio() {
        let par = |v: &str| {
            let d = ok(&format!(r#"<svg viewBox="0 0 10 10" preserveAspectRatio="{v}"/>"#));
            (d.align, d.slice)
        };
        assert_eq!(par("xMidYMid"), (Some((0.5, 0.5)), false));
        assert_eq!(par("xMinYMax slice"), (Some((0.0, 1.0)), true));
        assert_eq!(par("xMaxYMin meet"), (Some((1.0, 0.0)), false));
        assert_eq!(par("none"), (None, false));
        assert_eq!(par("none slice"), (None, true));
        assert_eq!(par("defer xMinYMin"), (Some((0.0, 0.0)), false));
        assert_eq!(ok(r#"<svg viewBox="0 0 10 10"/>"#).align, Some((0.5, 0.5)));
        for v in ["", "xMidYMid fit", "xmidymid", "xMidYMid meet slice", "xMidY", "xMidYMidd", "xMidZMid"] {
            bad(&format!(r#"<svg viewBox="0 0 10 10" preserveAspectRatio="{v}"/>"#), &["preserveAspectRatio"]);
        }
    }

    fn path_of(it: &Item) -> &[Seg] {
        match &it.shape {
            Shape::Path(p) => p,
            Shape::Text { .. } => panic!("text"),
        }
    }

    #[test]
    fn shapes_become_paths() {
        let d = ok(&svg(r#"<rect x="1" y="2" width="10" height="20"/>"#));
        assert_eq!(
            path_of(&d.items[0]),
            [Seg::Move(1.0, 2.0), Seg::Line(11.0, 2.0), Seg::Line(11.0, 22.0), Seg::Line(1.0, 22.0), Seg::Close]
        );
        let d = ok(&svg(r#"<line x1="1" y1="2" x2="3" y2="4" stroke="red"/>"#));
        assert_eq!(path_of(&d.items[0]), [Seg::Move(1.0, 2.0), Seg::Line(3.0, 4.0)]);
        let d = ok(&svg(r#"<polyline points="0,0 10,0 10 10"/><polygon points="0 0 5 0 5 5"/>"#));
        assert_eq!(path_of(&d.items[0]).len(), 3);
        assert_eq!(path_of(&d.items[1]).last(), Some(&Seg::Close));
        let d = ok(&svg(r#"<path d="M0 0h10v10z"/>"#));
        assert_eq!(path_of(&d.items[0]).len(), 4);
        // Circle and ellipse: four cubics through the axis points.
        let d = ok(&svg(r#"<circle cx="10" cy="20" r="5"/><ellipse cx="0" cy="0" rx="4" ry="2"/>"#));
        let c = path_of(&d.items[0]);
        assert_eq!((c.len(), c[0]), (6, Seg::Move(15.0, 20.0)));
        let Seg::Cubic(.., ex, ey) = c[1] else { panic!() };
        assert_eq!((ex, ey), (10.0, 25.0));
        let Seg::Cubic(.., ex, ey) = c[4] else { panic!() };
        assert_eq!((ex, ey), (15.0, 20.0));
        let Seg::Cubic(x1, y1, ..) = path_of(&d.items[1])[1] else { panic!() };
        assert!(close(x1, 4.0) && close(y1, 2.0 * KAPPA));
    }

    #[test]
    fn rounded_rect_corners() {
        let d = ok(&svg(r#"<rect width="20" height="10" rx="4"/>"#));
        let p = path_of(&d.items[0]);
        assert_eq!(p[0], Seg::Move(4.0, 0.0));
        assert_eq!(p[1], Seg::Line(16.0, 0.0));
        let Seg::Cubic(_, _, _, _, ex, ey) = p[2] else { panic!() };
        assert_eq!((ex, ey), (20.0, 4.0)); // ry follows rx
        // rx larger than half the width is clamped, and the zero-length line between corners is dropped.
        let d = ok(&svg(r#"<rect width="20" height="10" rx="50" ry="5"/>"#));
        let p = path_of(&d.items[0]);
        assert_eq!(p[0], Seg::Move(10.0, 0.0));
        assert!(!p.iter().any(|s| matches!(s, Seg::Line(10.0, 0.0))));
        assert_eq!(p.iter().filter(|s| matches!(s, Seg::Cubic(..))).count(), 4);
        // ry alone also sets rx.
        let d = ok(&svg(r#"<rect width="20" height="20" ry="3"/>"#));
        assert_eq!(path_of(&d.items[0])[0], Seg::Move(3.0, 0.0));
    }

    #[test]
    fn empty_shapes_draw_nothing() {
        let d = ok(&svg(
            r#"<rect width="0" height="5"/><circle r="0"/><ellipse rx="3" ry="0"/><polyline points="1 2"/><path/><path d=""/><rect height="5"/><line/>
               <path d="M1 1" stroke="red" fill="none"/>"#,
        ));
        // `line` without attributes is a zero-length line; `M1 1` alone is one move; both are legal paths.
        assert_eq!(d.items.len(), 2);
    }

    #[test]
    fn shape_rejects() {
        bad(&svg(r#"<rect width="-1" height="5"/>"#), &["rect", "width", "negative", "line 1"]);
        bad(&svg(r#"<circle r="-2"/>"#), &["circle", "r:", "negative"]);
        bad(&svg(r#"<rect width="5" height="5" rx="-1"/>"#), &["rx", "negative"]);
        bad(&svg(r#"<polyline points="1 2 3"/>"#), &["points", "odd"]);
        bad(&svg(r#"<polyline points="1 2 x"/>"#), &["points"]);
        bad(&svg(r#"<path d="M 0 0 L"/>"#), &["path", "d:"]);
        bad(&svg(r#"<path d="L 0 0"/>"#), &["must start with M"]);
        bad(&svg(r#"<rect width="5em" height="5"/>"#), &["width", "em"]);
        bad(&svg(r#"<rect width="50%" height="5"/>"#), &["width", "%"]);
        bad(&svg(r#"<rect pathLength="1" width="5" height="5"/>"#), &["pathLength", "rect"]);
        bad(&svg(r#"<circle cx="1" rx="2" r="2"/>"#), &["rx"]);
    }

    #[test]
    fn unit_lengths_are_user_units() {
        let d = ok(&svg(r#"<rect x="1in" y="3pt" width="10px" height="1mm"/>"#));
        let p = path_of(&d.items[0]);
        assert_eq!(p[0], Seg::Move(96.0, 4.0));
        let Seg::Line(x, _) = p[1] else { panic!() };
        assert_eq!(x, 106.0);
    }

    #[test]
    fn coordinates_out_of_range() {
        bad(&svg(r#"<rect x="32768" width="5" height="5"/>"#), &["rect", "out of range", "32767"]);
        bad(&svg(r#"<path d="M 0 0 L 1e5 0"/>"#), &["path", "out of range"]);
        bad(&svg(r#"<circle cx="32000" r="1000"/>"#), &["circle", "out of range"]);
        bad(&svg(r#"<path d="M 0 0 L 1e999 0"/>"#), &["path"]);
        ok(&svg(r#"<rect x="-32767" width="65534" height="5"/>"#));
        // Written numbers other than path coordinates are checked too.
        bad(&svg(r#"<rect width="5" height="5" transform="translate(40000 0)"/>"#), &["rect", "out of range"]);
        bad(&svg(r#"<rect width="5" height="5" stroke="red" stroke-width="1e5"/>"#), &["rect", "out of range"]);
        bad(&svg(r#"<rect width="5" height="5" stroke="red" stroke-dasharray="1 1e6"/>"#), &["out of range"]);
        bad(&svg(r#"<text x="50000">a</text>"#), &["text", "out of range"]);
        bad(&svg(r#"<text font-size="40000">a</text>"#), &["out of range"]);
        // A huge transform on an element that paints nothing writes nothing.
        ok(&svg(r#"<rect width="5" height="5" fill="none" transform="translate(40000 0)"/>"#));
        // Accumulated matrices are checked, not only each transform.
        bad(&svg(r#"<g transform="scale(1000)"><g transform="scale(1000)"><rect width="1" height="1"/></g></g>"#), &["out of range"]);
    }

    #[test]
    fn style_defaults_and_inheritance() {
        let d = ok(&svg(r#"<rect width="5" height="5"/>"#));
        let it = &d.items[0];
        assert_eq!(it.fill, Some(Fill::Rgb([0.0; 3])));
        assert!(it.stroke.is_none() && !it.even_odd);
        assert_eq!((it.fill_op, it.stroke_op), (OPAQUE, OPAQUE));
        let d = ok(&svg(
            r##"<g fill="#ff0000" stroke="blue" stroke-width="3" stroke-linecap="round" stroke-linejoin="bevel"
                  stroke-miterlimit="2" fill-rule="evenodd" stroke-dasharray="4 2" stroke-dashoffset="1">
                 <g stroke-width="5"><rect width="5" height="5"/></g>
               </g>"##,
        ));
        let it = &d.items[0];
        assert_eq!(it.fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
        assert!(it.even_odd);
        let s = it.stroke.as_ref().unwrap();
        assert_eq!(s.paint, Fill::Rgb([0.0, 0.0, 1.0]));
        assert_eq!((s.width, s.cap, s.join, s.miter, s.dash_offset), (5.0, 1, 2, 2.0, 1.0));
        assert_eq!(&*s.dash, [4.0, 2.0]);
    }

    #[test]
    fn root_properties_inherit() {
        let d = ok(r#"<svg viewBox="0 0 10 10" fill="red"><rect width="5" height="5"/></svg>"#);
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
    }

    #[test]
    fn style_beats_attribute() {
        let d = ok(&svg(r#"<rect width="5" height="5" fill="red" style="fill: lime; stroke:blue;stroke-width:2"/>"#));
        let it = &d.items[0];
        assert_eq!(it.fill, Some(Fill::Rgb([0.0, 1.0, 0.0])));
        assert_eq!(it.stroke.as_ref().unwrap().width, 2.0);
        // Declarations in a style attribute: later wins; `!important` is dropped.
        let d = ok(&svg(r#"<rect width="5" height="5" style="fill:red;fill:blue !important"/>"#));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([0.0, 0.0, 1.0])));
    }

    #[test]
    fn inherit_keyword_and_none() {
        let d = ok(&svg(r#"<g fill="red" stroke="blue"><rect width="5" height="5" fill="inherit" stroke="none"/></g>"#));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
        assert!(d.items[0].stroke.is_none());
        bad(&svg(r#"<g opacity="inherit"/>"#), &["opacity", "inherit"]);
    }

    #[test]
    fn current_color_resolves_at_the_element() {
        let d = ok(&svg(
            r#"<g color="red" fill="currentColor" stroke="currentColor"><rect width="5" height="5"/><rect width="5" height="5" color="blue"/></g>"#,
        ));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
        assert_eq!(d.items[1].fill, Some(Fill::Rgb([0.0, 0.0, 1.0])));
        assert_eq!(d.items[1].stroke.as_ref().unwrap().paint, Fill::Rgb([0.0, 0.0, 1.0]));
        let d = ok(&svg(r#"<rect width="5" height="5" fill="currentColor"/>"#));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([0.0; 3])));
    }

    #[test]
    fn nothing_painted_nothing_written() {
        let d = ok(&svg(r#"<rect width="5" height="5" fill="none"/><rect width="5" height="5" fill="none" stroke="red" stroke-width="0"/>"#));
        assert!(d.items.is_empty());
    }

    #[test]
    fn display_none_skips_the_subtree() {
        let d = ok(&svg(
            r#"<g display="none"><rect width="5" height="5"/></g><rect width="5" height="5" style="display:none"/><rect width="6" height="6" display="inline"/>"#,
        ));
        assert_eq!(d.items.len(), 1);
        // The subtree of a hidden element is not even validated for paint, but its names are.
        bad(&svg(r#"<g display="none"><foreignObject/></g>"#), &["foreignObject"]);
    }

    #[test]
    fn dash_arrays() {
        let d = ok(&svg(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="3, 2 1"/>"#));
        assert_eq!(&*d.items[0].stroke.as_ref().unwrap().dash, [3.0, 2.0, 1.0, 3.0, 2.0, 1.0]);
        let d = ok(&svg(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="5"/>"#));
        assert_eq!(&*d.items[0].stroke.as_ref().unwrap().dash, [5.0, 5.0]);
        let d = ok(&svg(r#"<g stroke-dasharray="5"><path d="M0 0L5 5" stroke="red" stroke-dasharray="none"/></g>"#));
        assert!(d.items[0].stroke.as_ref().unwrap().dash.is_empty());
        let thirty_two = vec!["1"; 32].join(" ");
        ok(&svg(&format!(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="{thirty_two}"/>"#)));
        bad(&svg(&format!(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="{thirty_two} 1"/>"#)), &["stroke-dasharray", "more than 32"]);
        bad(&svg(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="1 -1"/>"#), &["stroke-dasharray", "negative"]);
        bad(&svg(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="0 0"/>"#), &["stroke-dasharray", "sum"]);
    }

    #[test]
    fn property_rejects() {
        bad(&svg(r#"<rect width="5" height="5" fill="url(#g)"/>"#), &["fill", "names no element", "line 1"]);
        bad(&svg(r#"<rect width="5" height="5" stroke="url(#g)"/>"#), &["stroke", "names no element"]);
        bad(&svg(r#"<rect width="5" height="5" fill="url(file.svg#g)"/>"#), &["fill", "paint servers", "only url(#id)"]);
        bad(&svg(r#"<rect width="5" height="5" stroke-width="2em"/>"#), &["stroke-width", "em"]);
        bad(&svg(r#"<rect width="5" height="5" stroke-width="-1"/>"#), &["stroke-width", "negative"]);
        bad(&svg(r#"<rect width="5" height="5" stroke-miterlimit="0.5"/>"#), &["stroke-miterlimit"]);
        bad(&svg(r#"<rect width="5" height="5" stroke-linecap="arrow"/>"#), &["stroke-linecap"]);
        bad(&svg(r#"<rect width="5" height="5" stroke-linejoin="miter-clip"/>"#), &["stroke-linejoin"]);
        bad(&svg(r#"<rect width="5" height="5" fill-rule="odd"/>"#), &["fill-rule"]);
        bad(&svg(r#"<rect width="5" height="5" fill="nonsense"/>"#), &["fill", "nonsense"]);
        bad(&svg(r#"<rect width="5" height="5" fill="transparent"/>"#), &["transparent"]);
        bad(&svg(r#"<rect width="5" height="5" display="flex"/>"#), &["display"]);
        bad(&svg(r#"<rect width="5" height="5" style="fill:url(#g)"/>"#), &["fill", "names no element"]);
        bad(&svg(r#"<rect width="5" height="5" style="fill"/>"#), &["style"]);
        bad(&svg(r#"<rect width="5" height="5" style="x:1"/>"#), &["style", "x"]);
        bad(&svg(r#"<rect width="5" height="5" clip-path="url(#c)"/>"#), &["clip-path"]);
        bad(&svg(r#"<rect width="5" height="5" mask="url(#c)"/>"#), &["mask"]);
        bad(&svg(r#"<rect width="5" height="5" style="filter:blur(2px)"/>"#), &["filter"]);
        bad(&svg(r#"<path d="M0 0L5 5" marker-end="url(#m)"/>"#), &["marker-end"]);
        bad(&svg(r#"<rect width="5" height="5" visibility="hidden"/>"#), &["visibility"]);
        bad(&svg(r#"<rect width="5" height="5" foo="1"/>"#), &["unsupported attribute", "foo", "rect"]);
        bad(&svg(r##"<rect width="5" height="5" href="#a"/>"##), &["href", "use"]);
        bad(&svg(r#"<g transform="rotate(1 2)"/>"#), &["transform", "g"]);
        bad(&svg(r#"<defs transform="scale(2)"/>"#), &["transform"]);
        // Hints and attributes without effect are fine.
        ok(&svg(
            r#"<rect width="5" height="5" class="a" data-x="1" aria-label="x" role="img" focusable="false" shape-rendering="crispEdges"
                 style="font-style:italic;clip-path:none;overflow:hidden" vector-effect="none"/>"#,
        ));
    }

    #[test]
    fn element_rejects() {
        for el in [
            "style", "image", "filter", "mask", "pattern", "marker", "symbol",
            "switch", "foreignObject", "script", "a", "tspan", "textPath", "animate", "animateTransform", "set", "svg", "stop",
            "view", "font", "mpath", "unknown",
        ] {
            let tag = format!("<{el}>");
            bad(&svg(&format!("\n<{el}/>")), &[tag.as_str(), "line 2"]);
            bad(&svg(&format!("<defs><{el}/></defs>")), &[tag.as_str()]);
        }
        bad(&svg(r#"<text>a<tspan>b</tspan></text>"#), &["tspan"]);
        bad(&svg(r#"<text>a<g/></text>"#), &["<g> may not appear inside <text>"]);
        bad(&svg(r#"<rect width="1" height="1"><g/></rect>"#), &["<g> may not appear inside <rect>"]);
        bad(&svg(r#"<rect width="1" height="1"><animate/></rect>"#), &["animate"]);
        bad(&svg("<g>stray</g>"), &["character data"]);
        ok(&svg("<g>  \n </g><title>t</title><desc>d</desc><metadata/>"));
    }

    #[test]
    fn transforms_accumulate() {
        let d = ok(&svg(
            r#"<g transform="translate(10 20)"><g transform="scale(2)"><rect width="1" height="1" transform="rotate(90)"/></g></g>"#,
        ));
        let m = d.items[0].matrix;
        // translate * scale * rotate: x' = -2y + 10, y' = 2x + 20
        assert!(close(m.a, 0.0) && close(m.b, 2.0) && close(m.c, -2.0) && close(m.d, 0.0) && close(m.e, 10.0) && close(m.f, 20.0));
        let d = ok(&svg(r#"<rect width="1" height="1"/>"#));
        assert_eq!(d.items[0].matrix, Matrix::IDENTITY);
        bad(&svg(r#"<rect width="1" height="1" transform="foo(1)"/>"#), &["transform", "foo"]);
        // A singular transform renders nothing.
        let d = ok(&svg(r#"<g transform="scale(0)"><rect width="1" height="1"/></g><rect width="1" height="1" transform="matrix(1 2 2 4 0 0)"/>"#));
        assert!(d.items.is_empty());
    }

    #[test]
    fn use_expansion_and_inheritance() {
        let d = ok(&svg(
            r##"<defs><rect id="r" width="5" height="5"/><g id="g"><circle r="2"/><use href="#r" x="1"/></g></defs>
               <g fill="red"><use href="#r" x="10" y="20" transform="scale(2)"/><use xlink:href="#g" fill="blue" stroke="black"/></g>"##
                .replace("<use xlink", "<use xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink")
                .as_str(),
        ));
        assert_eq!(d.items.len(), 3);
        // translate(x, y) comes after the use's own transform: scale(2) then translate(10 20) in the use's space.
        let m = d.items[0].matrix;
        assert!(close(m.a, 2.0) && close(m.e, 20.0) && close(m.f, 40.0));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
        // The target inherits from the `use`, not from where it was defined.
        assert_eq!(d.items[1].fill, Some(Fill::Rgb([0.0, 0.0, 1.0])));
        assert!(d.items[1].stroke.is_some());
        assert_eq!(d.items[2].matrix.e, 1.0);
        // An element outside defs is drawn in place and can be used too.
        let d = ok(&svg(r##"<rect id="a" width="1" height="1"/><use href="#a" x="5"/>"##));
        assert_eq!(d.items.len(), 2);
        // A target's own properties beat the use's.
        let d = ok(&svg(r##"<defs><rect id="a" width="1" height="1" fill="blue"/></defs><use href="#a" fill="red"/>"##));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([0.0, 0.0, 1.0])));
        // Defs draw nothing in place.
        assert!(ok(&svg(r##"<defs><rect id="a" width="1" height="1"/></defs>"##)).items.is_empty());
    }

    #[test]
    fn use_rejects() {
        bad(&svg(r##"<use href="#nope"/>"##), &["use", "#nope", "no element"]);
        bad(&svg(r##"<use/>"##), &["use", "href"]);
        bad(&svg(r##"<use href="http://example.com/a.svg#x"/>"##), &["use", "href", "#id"]);
        bad(&svg(r##"<use href="file.svg"/>"##), &["href"]);
        bad(&svg(r##"<use href="#"/>"##), &["href"]);
        bad(&svg(r##"<defs id="d"/><use href="#d"/>"##), &["defs", "cannot be used"]);
        bad(&svg(r##"<rect id="a" width="1" height="1"/><rect id="a" width="1" height="1"/>"##), &["duplicate id", "\"a\"", "first used on line 1"]);
    }

    #[test]
    fn use_cycles() {
        bad(&svg(r##"<g id="a"><use href="#a"/></g>"##), &["cycle", "line 1"]);
        bad(&svg(r##"<use id="a" href="#a"/>"##), &["cycle"]);
        bad(&svg(r##"<defs><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></defs><use href="#a"/>"##), &["cycle"]);
        // A cycle that is never expanded is not visited.
        ok(&svg(r##"<defs><g id="a"><use href="#a"/></g></defs>"##));
        // The same target twice is not a cycle.
        let d = ok(&svg(r##"<defs><rect id="r" width="1" height="1"/></defs><use href="#r"/><use href="#r" x="3"/>"##));
        assert_eq!(d.items.len(), 2);
    }

    /// `n` levels of groups, each holding `fan` uses of the level below.
    fn bomb(levels: usize, fan: usize) -> String {
        let mut s = String::from(r##"<defs><rect id="l0" width="1" height="1"/>"##);
        for i in 1..=levels {
            s.push_str(&format!(r#"<g id="l{i}">"#));
            for _ in 0..fan {
                s.push_str(&format!(r##"<use href="#l{}"/>"##, i - 1));
            }
            s.push_str("</g>");
        }
        s.push_str(&format!(r##"</defs><use href="#l{levels}"/>"##));
        svg(&s)
    }

    #[test]
    fn use_bomb_fails_on_the_element_limit() {
        let t = std::time::Instant::now();
        // 10^9 rectangles if expanded.
        bad(&bomb(9, 10), &["elements after use expansion", "100000"]);
        bad(&bomb(14, 10), &["elements after use expansion"]);
        bad(&bomb(20, 10), &["deeper than 32"]);
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[test]
    fn use_depth_limit() {
        // A chain of uses (each its own level) deeper than 32 fails on depth before the element count.
        let mut s = String::from(r##"<defs><rect id="u0" width="1" height="1"/>"##);
        for i in 1..=40 {
            s.push_str(&format!(r##"<use id="u{i}" href="#u{}"/>"##, i - 1));
        }
        s.push_str(r##"</defs><use href="#u40"/>"##);
        bad(&svg(&s), &["deeper than 32"]);
        let mut s = String::from(r##"<defs><rect id="u0" width="1" height="1"/>"##);
        for i in 1..=29 {
            s.push_str(&format!(r##"<use id="u{i}" href="#u{}"/>"##, i - 1));
        }
        s.push_str(r##"</defs><use href="#u29"/>"##);
        // root(1) + use(2) + 29 uses + rect = 32 levels.
        assert_eq!(ok(&svg(&s)).items.len(), 1);
        s = s.replace(r##"<use href="#u29"/>"##, r##"<g><use href="#u29"/></g>"##);
        bad(&svg(&s), &["deeper than 32"]);
    }

    #[test]
    fn segment_limit_counts_expansion() {
        // One path of 100 000 segments used 11 times passes 1 000 000 after expansion.
        let d = "M0 0".to_string() + &" l0 0".repeat(99_999);
        let body = format!(r##"<defs><path id="p" d="{d}"/></defs>{}"##, r##"<use href="#p"/>"##.repeat(11));
        let t = std::time::Instant::now();
        bad(&svg(&body), &["segments", "use expansion"]);
        ok(&svg(&format!(r##"<defs><path id="p" d="{d}"/></defs>{}"##, r##"<use href="#p" stroke="red"/>"##.repeat(10))));
        assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    }

    #[test]
    fn segment_limit_in_the_document() {
        let one = "M0 0 l1 0 ".repeat(600_000);
        let body = format!(r#"<path d="{one}"/>"#);
        let t = std::time::Instant::now();
        bad(&svg(&body), &["path", "segments"]);
        // Three paths of 400 000 segments pass the limit together.
        let p = format!(r#"<path d="{}"/>"#, "M0 0 l1 0 ".repeat(150_000));
        bad(&svg(&p.repeat(4)), &["segments"]);
        assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    }

    #[test]
    fn a_huge_attribute_is_parsed_once() {
        // A 1 MB style used 50 000 times: parsed once, so this is fast.
        let style = format!("fill:red;{}", " ".repeat(1 << 20));
        let body = format!(r##"<defs><rect id="r" width="1" height="1" style="{style}"/></defs>{}"##, r##"<use href="#r"/>"##.repeat(40_000));
        let t = std::time::Instant::now();
        assert_eq!(ok(&svg(&body)).items.len(), 40_000);
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[test]
    fn opacity_rules() {
        let a = |body: &str| ok(&svg(body)).items.remove(0);
        let it = a(r#"<rect width="5" height="5" fill-opacity="0.5"/>"#);
        assert_eq!((it.fill_op, it.stroke_op), (5000, OPAQUE));
        let it = a(r#"<rect width="5" height="5" fill="none" stroke="red" stroke-opacity="0.25"/>"#);
        assert_eq!((it.fill_op, it.stroke_op), (OPAQUE, 2500));
        // A pair for a paint that is not used stays opaque, so equal-looking items share one pair.
        let it = a(r#"<rect width="5" height="5" fill-opacity="0.5" stroke-opacity="0.25"/>"#);
        assert_eq!((it.fill_op, it.stroke_op), (5000, OPAQUE));
        // `opacity` on a fill-only or stroke-only shape multiplies the matching opacity.
        let it = a(r#"<rect width="5" height="5" opacity="0.5" fill-opacity="0.5"/>"#);
        assert_eq!((it.fill_op, it.stroke_op), (2500, OPAQUE));
        let it = a(r#"<rect width="5" height="5" fill="none" stroke="red" opacity="0.4"/>"#);
        assert_eq!((it.fill_op, it.stroke_op), (OPAQUE, 4000));
        let it = a(r#"<g fill-opacity="0.5"><rect width="5" height="5"/></g>"#);
        assert_eq!(it.fill_op, 5000);
        // opacity does not inherit and 1 is no change.
        let d = ok(&svg(r#"<rect width="5" height="5" opacity="1"/><rect width="5" height="5" opacity="2"/>"#));
        assert!(d.items.iter().all(|i| i.fill_op == OPAQUE));
        let it = a(r#"<rect width="5" height="5" fill-opacity="50%"/>"#);
        assert_eq!(it.fill_op, 5000);
        let it = a(r#"<rect width="5" height="5" fill-opacity="3" stroke-opacity="-1"/>"#);
        assert_eq!(it.fill_op, OPAQUE);
        // Text: fill only.
        let it = a(r#"<text opacity="0.5">a</text>"#);
        assert_eq!(it.fill_op, 5000);
        // Nothing painted: nothing to blend.
        assert!(ok(&svg(r#"<rect width="5" height="5" fill="none" opacity="0.5"/>"#)).items.is_empty());
    }

    #[test]
    fn opacity_that_needs_a_group_is_rejected() {
        let both = r#"<rect width="5" height="5" stroke="red" opacity="0.5"/>"#;
        bad(&svg(both), &["rect", "opacity", "filled and stroked", "line 1"]);
        bad(&svg(r#"<g opacity="0.5"><rect width="5" height="5"/></g>"#), &["g", "opacity", "group"]);
        bad(&svg(r##"<defs><rect id="a" width="1" height="1"/></defs><use href="#a" opacity="0.5"/>"##), &["use", "opacity"]);
        bad(&format!(r#"<svg viewBox="0 0 1 1" opacity="0.5">{}</svg>"#, r#"<rect width="1" height="1"/>"#), &["svg", "opacity"]);
        // opacity="0" on a group is an error too; opacity="1" is not.
        bad(&svg(r#"<g opacity="0"/>"#), &["opacity"]);
        ok(&svg(r#"<g opacity="1"><rect width="5" height="5" opacity="1" stroke="red"/></g>"#));
        // Through use: the target's own opacity is checked where it is drawn.
        bad(&svg(r##"<defs><rect id="a" width="1" height="1" stroke="red" opacity="0.5"/></defs><use href="#a"/>"##), &["rect", "opacity"]);
        bad(&svg(r#"<rect width="5" height="5" opacity="x"/>"#), &["opacity"]);
    }

    #[test]
    fn text_items() {
        let d = ok(&svg(
            r#"<text x="10" y="20" font-size="12" fill="red">  Hello
                 world  </text>"#,
        ));
        let Shape::Text { font, size, x, y, text } = &d.items[0].shape else { panic!() };
        assert_eq!((*font, *size, *x, *y, &**text), (Font::Helvetica, 12.0, 10.0, 20.0, "Hello world"));
        assert_eq!(d.items[0].fill, Some(Fill::Rgb([1.0, 0.0, 0.0])));
        assert!(d.items[0].stroke.is_none());
        let face = |attrs: &str| {
            let d = ok(&svg(&format!(r#"<text {attrs}>a</text>"#)));
            let Shape::Text { font, .. } = d.items[0].shape else { panic!() };
            font
        };
        assert_eq!(face(r#"font-family="monospace""#), Font::Courier);
        assert_eq!(face(r#"font-family="'Courier New', serif""#), Font::Courier);
        assert_eq!(face(r#"font-family="Courier""#), Font::Courier);
        assert_eq!(face(r#"font-family="Courier" font-weight="bold""#), Font::CourierBold);
        assert_eq!(face(r#"font-weight="600""#), Font::HelveticaBold);
        assert_eq!(face(r#"font-weight="500""#), Font::Helvetica);
        assert_eq!(face(r#"font-weight="700" style="font-weight:normal""#), Font::Helvetica);
        assert_eq!(face(r#"font-family="Georgia, serif""#), Font::TimesRoman);
        assert_eq!(face(r#"font-family="'Times New Roman'" font-weight="bold""#), Font::TimesBold);
        assert_eq!(face(r#"font-family="Papyrus""#), Font::Helvetica);
        assert_eq!(face(r#"font-family="Arial, monospace""#), Font::Helvetica);
        assert_eq!(face(r#"font-family="Papyrus, monospace""#), Font::Courier);
        assert_eq!(face(r#"font-style="italic""#), Font::HelveticaOblique);
        assert_eq!(face(r#"font-style="oblique 10deg" font-weight="bold""#), Font::HelveticaBoldOblique);
        assert_eq!(face(r#"font-family="serif" font-style="italic""#), Font::TimesItalic);
        assert_eq!(face(r#"font-family="monospace" font-weight="700" font-style="oblique""#), Font::CourierBoldOblique);
        // A value the property does not know leaves the (inherited) slant alone, as it always did.
        assert_eq!(face(r#"font-style="slanty""#), Font::Helvetica);
        bad(&svg(r#"<text font-weight="heavy">a</text>"#), &["font-weight"]);
        bad(&svg(r#"<text font-size="large">a</text>"#), &["font-size"]);
        bad(&svg(r#"<text text-anchor="center">a</text>"#), &["text-anchor"]);
        bad(&svg(r#"<text x="1 2">ab</text>"#), &["text", "x"]);
        bad(&svg(r#"<text dx="3">a</text>"#), &["dx"]);
    }

    #[test]
    fn text_anchor_moves_the_start() {
        let w = f64::from(Font::Helvetica.text_width("Hello", 10.0));
        let at = |anchor: &str| {
            let d = ok(&svg(&format!(r#"<text x="50" y="5" font-size="10" text-anchor="{anchor}">Hello</text>"#)));
            let Shape::Text { x, .. } = d.items[0].shape else { panic!() };
            x
        };
        assert_eq!(at("start"), 50.0);
        assert!(close(at("middle"), 50.0 - w / 2.0));
        assert!(close(at("end"), 50.0 - w));
        // Inherited from a group.
        let d = ok(&svg(r#"<g text-anchor="end"><text x="50" font-size="10">Hello</text></g>"#));
        let Shape::Text { x, .. } = d.items[0].shape else { panic!() };
        assert!(close(x, 50.0 - w));
    }

    #[test]
    fn text_whitespace() {
        let t = |attrs: &str, body: &str| {
            let d = ok(&svg(&format!(r#"<text {attrs}>{body}</text>"#)));
            match &d.items.first().map(|i| &i.shape) {
                Some(Shape::Text { text, .. }) => text.to_string(),
                _ => String::new(),
            }
        };
        assert_eq!(t("", " a \t b\n\n c "), "a b c");
        assert_eq!(t(r#"xml:space="preserve""#, " a  b\nc "), " a  b c ");
        assert_eq!(t("", "a &amp; b &#65;"), "a & b A");
        assert_eq!(t("", "<![CDATA[x < y]]>"), "x < y");
        assert_eq!(t("", "   "), ""); // nothing to draw
        assert_eq!(t("", "\u{4e2d}\u{e9}"), "\u{4e2d}\u{e9}"); // WinAnsi mapping happens when writing
    }

    #[test]
    fn stroked_text_is_rejected() {
        bad(&svg(r#"<text stroke="red">a</text>"#), &["text", "stroked", "line 1"]);
        bad(&svg(r#"<g stroke="red"><text>a</text></g>"#), &["stroked"]);
        ok(&svg(r#"<g stroke="red"><text stroke="none">a</text></g>"#));
        // Empty or fill-less text draws nothing, so stroke does not matter.
        ok(&svg(r#"<text stroke="red"></text><text stroke="red" fill="none">a</text>"#));
    }

    #[test]
    fn element_count_includes_everything_visited() {
        // Counted: the root, the group, and a `use` and its target each (a `defs` is not visited).
        let defs = r##"<defs><rect id="r" width="1" height="1"/></defs>"##;
        let uses = |n: usize| r##"<use href="#r"/>"##.repeat(n);
        assert_eq!(MAX_SVG_ELEMENTS, 100_000);
        assert_eq!(ok(&svg(&format!("{defs}<g>{}</g>", uses(49_999)))).items.len(), 49_999); // 1 + 1 + 2 * 49 999
        bad(&svg(&format!("{defs}<g>{}</g>", uses(50_000))), &["after use expansion", "100000"]);
        bad(&svg(&format!("<g>{}</g>", r#"<rect width="1" height="1"/>"#.repeat(MAX_SVG_ELEMENTS))), &["element"]);
    }

    #[test]
    fn hostile_numbers_are_errors_not_panics() {
        for v in ["1e39", "1e-39", "1e999", "NaN", "nan", "inf", "Infinity", "-1e400", "0x10", "1..2", "--1", "1e", "e5", ".", "+", "1,5"] {
            for attr in ["x", "width", "r", "stroke-width", "font-size"] {
                let _ = doc(&svg(&format!(r#"<rect {attr}="{v}" width="3" height="3" stroke="red"/>"#)));
            }
            let _ = doc(&svg(&format!(r#"<path d="M {v} {v}"/><g transform="scale({v})"/>"#)));
            let _ = doc(&format!(r#"<svg width="{v}" height="{v}"/>"#));
            let _ = doc(&format!(r#"<svg viewBox="{v} {v} {v} {v}"/>"#));
        }
        bad(&svg(r#"<rect x="1e39" width="3" height="3"/>"#), &["rect"]);
        // 1e-39 is a valid positive number; it rounds to nothing visible but must not break the build.
        ok(&svg(r#"<rect x="1e-39" width="1e-39" height="3"/>"#));
    }

    #[test]
    fn defs_below_a_group_are_not_drawn_but_their_ids_resolve() {
        let d = ok(&svg(
            r##"<g><defs><rect id="r" width="2" height="2"/><defs><rect id="s" width="3" height="3"/></defs></defs></g><use href="#r"/><use href="#s"/>"##,
        ));
        assert_eq!(d.items.len(), 2);
        assert!(ok(&svg(r#"<g><defs><rect width="2" height="2"/></defs></g>"#)).items.is_empty());
        bad(&svg(r##"<g><defs id="d"/></g><use href="#d"/>"##), &["defs", "cannot be used"]);
        bad(&svg(r##"<g><defs><rect id="r" width="1" height="1"/></defs></g><rect id="r" width="1" height="1"/>"##), &["duplicate id"]);
    }

    #[test]
    fn text_is_charged_to_one_budget_after_use_expansion() {
        let t = "A".repeat(MAX_SVG_TEXT_BYTES / 2 + 1);
        let defs = format!(r##"<defs><text id="t">{t}</text></defs>"##);
        assert_eq!(ok(&svg(&format!(r##"{defs}<use href="#t"/>"##))).items.len(), 1);
        bad(&svg(&format!(r##"{defs}<use href="#t"/><use href="#t"/>"##)), &["text", "use expansion", &MAX_SVG_TEXT_BYTES.to_string()]);
        bad(&svg(&format!("<text>{}</text>", "A".repeat(MAX_SVG_TEXT_BYTES + 1))), &["text", "use expansion"]);
        // Text that draws nothing is not charged.
        let hidden = format!(r##"{defs}<use href="#t" fill="none"/><use href="#t" fill="none"/><use href="#t"/>"##);
        assert_eq!(ok(&svg(&hidden)).items.len(), 1);
        // The uses share one string.
        let d = ok(&svg(r##"<defs><text id="t">hi</text></defs><use href="#t"/><use href="#t" x="5"/>"##));
        let texts: Vec<&Arc<str>> = d.items.iter().map(|i| match &i.shape {
            Shape::Text { text, .. } => text,
            _ => panic!("not text"),
        }).collect();
        assert!(texts.len() == 2 && Arc::ptr_eq(texts[0], texts[1]));
    }

    #[test]
    fn every_shape_checks_the_segment_budget() {
        // The shape element alone, analysed with `used` segments already spent by earlier elements.
        let analyze_with = |used: usize, el: &str| {
            let x = xml::parse(format!(r#"<svg viewBox="0 0 1 1">{el}</svg>"#).as_bytes(), MAX_SVG_DEPTH, MAX_SVG_ELEMENTS).unwrap();
            let Child::Element(shape) = &x.children[0] else { panic!() };
            let mut p = Pass1::default();
            p.segments = used;
            analyze(shape, false, &mut p).map(|_| p.segments)
        };
        for el in [
            r#"<rect width="1" height="1"/>"#,
            r#"<circle r="1"/>"#,
            r#"<ellipse rx="1" ry="1"/>"#,
            r#"<line x2="1"/>"#,
            r#"<polyline points="0,0 1,1"/>"#,
            r#"<polygon points="0,0 1,1 2,0"/>"#,
            r#"<path d="M0 0L1 1"/>"#,
        ] {
            // Exactly spent, and already past the limit (which once underflowed): both are errors.
            for used in [MAX_SVG_SEGMENTS, MAX_SVG_SEGMENTS + 3] {
                let e = analyze_with(used, el).unwrap_err();
                assert!(e.contains("segments"), "{el} after {used}: {e}");
            }
            assert!(analyze_with(0, el).is_ok(), "{el}");
        }
        // A rect needs 5 segments: 4 left is not enough, 5 is.
        let rect = r#"<rect width="1" height="1"/>"#;
        assert!(analyze_with(MAX_SVG_SEGMENTS - 4, rect).is_err());
        assert_eq!(analyze_with(MAX_SVG_SEGMENTS - 5, rect), Ok(MAX_SVG_SEGMENTS));
        // A shape that draws nothing needs no budget.
        assert_eq!(analyze_with(MAX_SVG_SEGMENTS, r#"<rect width="0" height="1"/>"#), Ok(MAX_SVG_SEGMENTS));
    }

    #[test]
    fn values_that_write_as_zero_are_rejected() {
        let dash = |d: &str| svg(&format!(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="{d}"/>"#));
        bad(&dash("0.00001"), &["stroke-dasharray", "written as 0"]);
        bad(&dash("0.00001 0.00004"), &["stroke-dasharray"]);
        ok(&dash("0.00001 3"));
        ok(&dash("0.0001"));
        bad(&svg(r#"<text font-size="0.00001">a</text>"#), &["font-size"]);
        bad(&svg(r#"<text style="font-size:0.00004">a</text>"#), &["font-size"]);
        ok(&svg(r#"<text font-size="0.0001">a</text>"#));
        ok(&svg(r#"<text font-size="0">a</text>"#)); // draws nothing, as before
    }

    #[test]
    fn small_matrices_are_kept_and_singular_ones_rejected() {
        let d = ok(&svg(r#"<g transform="scale(0.00001)"><rect width="1000" height="1000"/></g>"#));
        assert_eq!((d.items[0].matrix.a, d.items[0].matrix.d), (0.00001, 0.00001));
        bad(&svg(r#"<g transform="scale(1e-14)"><rect width="1" height="1"/></g>"#), &["transform", "singular"]);
        bad(&svg(r#"<rect width="1" height="1" transform="matrix(1 1 1 1.0000001 0 0)"/>"#), &["transform", "singular"]);
        // Exactly singular is not drawn, as SVG says, and is not an error.
        assert!(ok(&svg(r#"<rect width="1" height="1" transform="scale(0)"/>"#)).items.is_empty());
        ok(&svg(r#"<rect width="1" height="1" transform="matrix(1 1 1 1.001 0 0)"/>"#));
    }

    #[test]
    fn a_clip_path_clips_its_element_and_its_subtree() {
        let d = ok(&svg(
            r##"<defs><clipPath id="c"><rect x="10" y="10" width="20" height="20" transform="translate(1 2)"/></clipPath></defs>
            <g clip-path="url(#c)" transform="translate(5 0)"><rect width="50" height="50"/><circle r="3"/></g><rect width="5" height="5"/>"##,
        ));
        assert_eq!(d.items.len(), 3);
        for it in &d.items[..2] {
            assert_eq!(it.clips.len(), 1);
            // The clip is in the user space of the group (its transform included), with the shape's own transform.
            assert_eq!(it.clips[0].segs[0], Seg::Move(16.0, 12.0));
            assert!(!it.clips[0].even_odd);
        }
        assert!(Arc::ptr_eq(&d.items[0].clips[0], &d.items[1].clips[0]));
        assert!(d.items[2].clips.is_empty());
    }

    #[test]
    fn clips_of_nested_elements_intersect_outermost_first() {
        let d = ok(&svg(
            r##"<clipPath id="a"><rect width="9" height="9"/></clipPath><clipPath id="b" clip-rule="evenodd"><circle r="4"/></clipPath>
            <g clip-path="url(#a)"><rect width="5" height="5" clip-path="url(#b)"/></g>"##,
        ));
        let c = &d.items[0].clips;
        assert_eq!(c.len(), 2);
        assert!(!c[0].even_odd && c[1].even_odd);
        assert_eq!(c[0].segs.len(), 5);
    }

    #[test]
    fn clip_rule_comes_from_the_shape_then_the_clip_path() {
        let rule = |attrs: &str, child: &str| {
            let s = format!(r##"<clipPath id="c" {attrs}><rect width="9" height="9" {child}/></clipPath><rect width="5" height="5" clip-path="url(#c)"/>"##);
            ok(&svg(&s)).items[0].clips[0].even_odd
        };
        assert!(!rule("", ""));
        assert!(rule(r#"clip-rule="evenodd""#, ""));
        assert!(!rule(r#"clip-rule="evenodd""#, r#"clip-rule="nonzero""#));
        assert!(rule("", r#"style="clip-rule:evenodd""#));
        // The fill rule is not the clip rule.
        assert!(!rule("", r#"fill-rule="evenodd""#));
    }

    #[test]
    fn a_use_is_clipped_in_the_space_that_includes_its_x_and_y() {
        let d = ok(&svg(
            r##"<clipPath id="c"><rect width="10" height="10"/></clipPath><defs><rect id="r" width="50" height="50"/></defs>
            <use href="#r" x="20" y="30" clip-path="url(#c)"/>"##,
        ));
        assert_eq!(d.items[0].clips[0].segs[0], Seg::Move(20.0, 30.0));
        assert_eq!(d.items[0].matrix.e, 20.0);
    }

    #[test]
    fn a_clip_without_area_hides_what_it_clips() {
        for clip in [
            r#"<clipPath id="c"/>"#,
            r#"<clipPath id="c"><rect width="0" height="5"/></clipPath>"#,
            r#"<clipPath id="c"><rect width="5" height="5" display="none"/></clipPath>"#,
            r#"<clipPath id="c"><rect width="5" height="5" transform="scale(0)"/></clipPath>"#,
            r#"<clipPath id="c" transform="scale(0)"><rect width="5" height="5"/></clipPath>"#,
        ] {
            let d = ok(&svg(&format!(r##"{clip}<g clip-path="url(#c)"><rect width="5" height="5"/></g><rect width="5" height="5"/>"##)));
            assert_eq!(d.items.len(), 1, "{clip}");
            assert!(d.items[0].clips.is_empty(), "{clip}");
        }
    }

    #[test]
    fn clip_path_none_and_unreferenced_clips_change_nothing() {
        let d = ok(&svg(
            r##"<clipPath id="c" clipPathUnits="userSpaceOnUse"><rect width="9" height="9"/></clipPath>
            <rect width="5" height="5" clip-path="none"/><rect width="5" height="5" style="clip-path:url( '#c' )"/>"##,
        ));
        assert_eq!(d.items.len(), 2);
        assert!(d.items[0].clips.is_empty());
        assert_eq!(d.items[1].clips.len(), 1);
    }

    #[test]
    fn clip_path_rejects() {
        let with = |clip: &str| svg(&format!(r##"{clip}<rect width="5" height="5" clip-path="url(#c)"/>"##));
        bad(&with(""), &["clip-path", "#c", "names no element"]);
        bad(&svg(r##"<rect id="c" width="1" height="1"/><rect width="5" height="5" clip-path="url(#c)"/>"##), &["clip-path", "not a clipPath"]);
        bad(&svg(r#"<rect width="5" height="5" clip-path="circle(5)"/>"#), &["clip-path", "url(#id)"]);
        bad(&svg(r#"<rect width="5" height="5" clip-path="url(https://x/y.svg#c)"/>"#), &["clip-path"]);
        bad(&svg(r#"<rect width="5" height="5" clip-path="inherit"/>"#), &["clip-path"]);
        bad(&with(r#"<clipPath id="c"><rect width="1" height="1"/><rect width="2" height="2"/></clipPath>"#), &["more than one shape", "union"]);
        bad(&with(r#"<clipPath id="c"><text>x</text></clipPath>"#), &["<text>", "clipPath"]);
        bad(&with(r#"<clipPath id="c"><g/></clipPath>"#), &["<g>", "<clipPath>"]);
        bad(&with(r##"<clipPath id="c"><use href="#c"/></clipPath>"##), &["<use>", "clipPath"]);
        bad(&with(r#"<clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="1" height="1"/></clipPath>"#), &["clipPathUnits", "objectBoundingBox"]);
        bad(&with(r##"<clipPath id="d"/><clipPath id="c" clip-path="url(#d)"><rect width="1" height="1"/></clipPath>"##), &["clip-path", "nested"]);
        bad(&with(r##"<clipPath id="d"/><clipPath id="c"><rect width="1" height="1" clip-path="url(#d)"/></clipPath>"##), &["clip-path", "shape of a clipPath"]);
        bad(&with(r#"<clipPath id="c">text</clipPath>"#), &["character data"]);
        bad(&svg(r#"<rect width="5" height="5" clip-rule="evenodd"/>"#), &["clip-rule", "clipPath"]);
        bad(&with(r#"<clipPath id="c" clip-rule="sideways"><rect width="1" height="1"/></clipPath>"#), &["clip-rule"]);
        bad(&with(r#"<clipPath id="c"><rect id="a" width="1" height="1"/></clipPath>"#), &["id", "shape of a clipPath"]);
        bad(&svg(r##"<clipPath id="c"/><rect width="5" height="5" clip-path="url(&quot;#c')"/>"##), &["clip-path", "url(#id)"]);
        bad(&with(r##"<clipPath id="c"><rect width="1" height="1"/></clipPath><use href="#c"/>"##), &["names a <clipPath>"]);
        bad(&with(r#"<clipPath id="c"><rect width="1e9" height="1"/></clipPath>"#), &["out of range"]);
        // A clip mapped to a user space that puts it out of range.
        bad(
            &svg(r##"<clipPath id="c"><rect width="9" height="9"/></clipPath><g transform="scale(100000)"><rect width="5" height="5" clip-path="url(#c)"/></g>"##),
            &["clip-path", "out of range"],
        );
    }

    #[test]
    fn clips_count_against_the_segment_budget_for_every_item() {
        let many = " l1 0".repeat(2000);
        let s = svg(&format!(
            r##"<clipPath id="c"><path d="M0 0{many}"/></clipPath><g clip-path="url(#c)">{}</g>"##,
            r#"<rect width="1" height="1"/>"#.repeat(600)
        ));
        bad(&s, &["segments", "clips included"]);
    }

    fn grad(d: &Doc, i: usize) -> (&Gradient, Matrix) {
        match &d.items[i].fill {
            Some(Fill::Gradient(g, m)) => (g, **m),
            o => panic!("not a gradient: {o:?}"),
        }
    }

    const RB: &str = r##"<stop offset="0" stop-color="red"/><stop offset="1" stop-color="#0000ff"/>"##;

    #[test]
    fn a_bounding_box_gradient_maps_its_unit_square_onto_the_shape() {
        let d = ok(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><rect x="10" y="20" width="40" height="10" fill="url(#g)"/>"##)));
        let (g, m) = grad(&d, 0);
        assert_eq!(g.geom, Geom::Linear { x1: 0.0, y1: 0.0, x2: 1.0, y2: 0.0 });
        assert_eq!(g.stops, [Stop { offset: 0.0, rgb: [1.0, 0.0, 0.0] }, Stop { offset: 1.0, rgb: [0.0, 0.0, 1.0] }]);
        assert_eq!(m, Matrix { a: 40.0, b: 0.0, c: 0.0, d: 10.0, e: 10.0, f: 20.0 });
        // gradientTransform acts in the box's unit space, before the box mapping.
        let d = ok(&svg(&format!(
            r##"<linearGradient id="g" gradientTransform="translate(0.5 0)">{RB}</linearGradient><rect x="10" y="20" width="40" height="10" fill="url(#g)"/>"##
        )));
        assert_eq!(grad(&d, 0).1, Matrix { a: 40.0, b: 0.0, c: 0.0, d: 10.0, e: 30.0, f: 20.0 });
    }

    #[test]
    fn a_user_space_gradient_keeps_its_own_coordinates() {
        let d = ok(&svg(&format!(
            r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="5" y1="6" x2="7" y2="8" gradientTransform="scale(2)">{RB}</linearGradient><rect width="9" height="9" fill="url(#g)" stroke="url(#g)"/>"##
        )));
        let (g, m) = grad(&d, 0);
        assert_eq!(g.geom, Geom::Linear { x1: 5.0, y1: 6.0, x2: 7.0, y2: 8.0 });
        assert_eq!(m, Matrix { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 0.0, f: 0.0 });
        // The stroke uses the same gradient and the same matrix.
        match &d.items[0].stroke.as_ref().unwrap().paint {
            Fill::Gradient(sg, sm) => assert!(std::ptr::eq(&**sg, g) && **sm == m),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn radial_gradients_and_their_defaults() {
        let d = ok(&svg(&format!(r##"<radialGradient id="g">{RB}</radialGradient><rect width="10" height="10" fill="url(#g)"/>"##)));
        assert_eq!(grad(&d, 0).0.geom, Geom::Radial { cx: 0.5, cy: 0.5, r: 0.5, fx: 0.5, fy: 0.5 });
        let d = ok(&svg(&format!(
            r##"<radialGradient id="g" cx="30%" cy="0.4" r="0.25" fx="0.2" fy="0.45">{RB}</radialGradient><rect width="10" height="10" fill="url(#g)"/>"##
        )));
        assert_eq!(grad(&d, 0).0.geom, Geom::Radial { cx: 0.3, cy: 0.4, r: 0.25, fx: 0.2, fy: 0.45 });
    }

    #[test]
    fn stops_are_clamped_ordered_padded_and_separated() {
        let one = |stops: &str| -> Vec<(f64, [f64; 3])> {
            let d = ok(&svg(&format!(r##"<linearGradient id="g">{stops}</linearGradient><rect width="10" height="10" fill="url(#g)"/>"##)));
            grad(&d, 0).0.stops.iter().map(|s| (s.offset, s.rgb)).collect()
        };
        // Percentages, clamping, and an offset below its predecessor is raised to it.
        let s = one(r#"<stop offset="-1" stop-color="red"/><stop offset="50%" stop-color="lime"/><stop offset="0.25" stop-color="blue"/><stop offset="2" stop-color="white"/>"#);
        let offs: Vec<f64> = s.iter().map(|p| p.0).collect();
        assert_eq!(offs.len(), 4);
        assert_eq!((offs[0], offs[3]), (0.0, 1.0));
        assert!(offs[1] > 0.49 && offs[1] < 0.51 && offs[2] > offs[1] && offs[2] < 0.51, "{offs:?}");
        // Padding: a first stop after 0 and a last stop before 1 are extended with their own colour.
        let s = one(r#"<stop offset="0.25" stop-color="red"/><stop offset="0.75" stop-color="blue"/>"#);
        assert_eq!(s.iter().map(|p| p.0).collect::<Vec<_>>(), [0.0, 0.25, 0.75, 1.0]);
        assert_eq!((s[0].1, s[3].1), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        // Equal offsets (a hard edge) are separated, strictly increasing, and stay where they are to 1e-4.
        let s = one(r#"<stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="red"/><stop offset="0.5" stop-color="blue"/><stop offset="1" stop-color="blue"/>"#);
        let offs: Vec<f64> = s.iter().map(|p| p.0).collect();
        assert!(offs.windows(2).all(|w| w[0] < w[1]), "{offs:?}");
        assert!((offs[1] - 0.5).abs() < 1e-4 && (offs[2] - 0.5).abs() < 1e-4, "{offs:?}");
        // Everything at 0 or at 1.
        for stops in [
            r#"<stop offset="0" stop-color="red"/><stop offset="0" stop-color="blue"/>"#,
            r#"<stop offset="1" stop-color="red"/><stop offset="1" stop-color="blue"/>"#,
            r#"<stop offset="0" stop-color="red"/><stop offset="0" stop-color="lime"/><stop offset="1" stop-color="lime"/><stop offset="1" stop-color="blue"/>"#,
        ] {
            let offs: Vec<f64> = one(stops).iter().map(|p| p.0).collect();
            assert!(offs.windows(2).all(|w| w[0] < w[1]) && offs[0] == 0.0 && *offs.last().unwrap() == 1.0, "{stops}: {offs:?}");
        }
        // Colours: the default is black and a `style` declaration works.
        let s = one(r##"<stop/><stop offset="1" style="stop-color:#fff"/>"##);
        assert_eq!((s[0].1, s[1].1), ([0.0; 3], [1.0; 3]));
    }

    #[test]
    fn degenerate_gradients_follow_svg() {
        let fill = |def: &str| -> Option<Fill> {
            let d = ok(&svg(&format!(r##"{def}<rect width="10" height="10" fill="url(#g)"/>"##)));
            d.items.first().and_then(|i| i.fill.clone())
        };
        // No stops: nothing is painted. One stop, or coinciding points, or a zero radius: the last stop's colour.
        assert_eq!(fill(r#"<linearGradient id="g"/>"#), None);
        assert_eq!(fill(r#"<linearGradient id="g"><stop stop-color="lime"/></linearGradient>"#), Some(Fill::Rgb([0.0, 1.0, 0.0])));
        assert_eq!(fill(&format!(r#"<linearGradient id="g" x1="0.3" x2="0.3">{RB}</linearGradient>"#)), Some(Fill::Rgb([0.0, 0.0, 1.0])));
        assert_eq!(fill(&format!(r#"<radialGradient id="g" r="0">{RB}</radialGradient>"#)), Some(Fill::Rgb([0.0, 0.0, 1.0])));
        // A gradient that cannot be inverted paints nothing.
        assert_eq!(fill(&format!(r#"<linearGradient id="g" gradientTransform="scale(0)">{RB}</linearGradient>"#)), None);
        // A box with no width or height paints nothing in bounding-box units, but a user-space gradient paints.
        let d = ok(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><path d="M0 5 H10" stroke="url(#g)" fill="none"/>"##)));
        assert!(d.items.is_empty());
        let d = ok(&svg(&format!(r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="10">{RB}</linearGradient><path d="M0 5 H10" stroke="url(#g)" fill="none"/>"##)));
        assert_eq!(d.items.len(), 1);
    }

    #[test]
    fn the_bounding_box_has_the_curve_extrema() {
        let b = path_bbox(&[Seg::Move(0.0, 0.0), Seg::Cubic(0.0, 10.0, 10.0, 10.0, 10.0, 0.0), Seg::Close]).unwrap();
        assert!(close(b[0], 0.0) && close(b[1], 0.0) && close(b[2], 10.0) && close(b[3], 7.5), "{b:?}");
        // A circle path: the box is the circle's, not the control polygon's.
        let d = ok(&svg(r#"<circle cx="50" cy="20" r="10"/>"#));
        let Shape::Path(p) = &d.items[0].shape else { panic!() };
        let b = path_bbox(p).unwrap();
        assert!(close(b[0], 40.0) && close(b[1], 10.0) && close(b[2], 60.0) && close(b[3], 30.0), "{b:?}");
        // A curve that leaves the endpoints' box on both sides in x.
        let b = path_bbox(&[Seg::Move(0.0, 0.0), Seg::Cubic(-20.0, 0.0, 30.0, 10.0, 10.0, 10.0)]).unwrap();
        assert!(b[0] < -2.0 && b[2] > 10.0, "{b:?}");
        assert_eq!(path_bbox(&[]), None);
    }

    #[test]
    fn a_gradient_follows_its_item_through_groups_and_use() {
        let d = ok(&svg(&format!(
            r##"<defs><linearGradient id="g">{RB}</linearGradient><rect id="r" width="10" height="10" fill="url(#g)"/></defs>
            <use href="#r" x="5"/><g transform="translate(0 7)"><use href="#r"/></g>"##
        )));
        assert_eq!(d.items.len(), 2);
        // The local matrix is in the item's own user space; the item's matrix carries the placement.
        assert_eq!(grad(&d, 0).1, Matrix { a: 10.0, b: 0.0, c: 0.0, d: 10.0, e: 0.0, f: 0.0 });
        assert_eq!(d.items[0].matrix.e, 5.0);
        assert_eq!(d.items[1].matrix.f, 7.0);
        assert!(std::ptr::eq(grad(&d, 0).0, grad(&d, 1).0));
    }

    #[test]
    fn gradient_rejects() {
        let g = |attrs: &str, body: &str| svg(&format!(r##"<linearGradient id="g" {attrs}>{body}</linearGradient><rect width="5" height="5" fill="url(#g)"/>"##));
        bad(&g(r#"spreadMethod="reflect""#, RB), &["spreadMethod", "pad", "reflect"]);
        bad(&g(r#"spreadMethod="repeat""#, RB), &["spreadMethod"]);
        bad(&g(r##"href="#h""##, RB), &["href", "another gradient"]);
        bad(&g(r#"gradientUnits="viewport""#, RB), &["gradientUnits"]);
        bad(&g(r#"gradientTransform="skew(1)""#, RB), &["gradientTransform"]);
        // A percentage in user-space units is a fraction of the root viewport (100 x 50 here).
        let d = ok(&g(r#"x1="5%" gradientUnits="userSpaceOnUse""#, RB));
        assert_eq!(grad(&d, 0).0.geom, Geom::Linear { x1: 5.0, y1: 0.0, x2: 100.0, y2: 0.0 });
        bad(&g(r#"x1="1e9""#, RB), &["x1", "out of range"]);
        bad(&g("", r#"<stop offset="x"/>"#), &["<stop>", "offset"]);
        bad(&g("", r#"<stop stop-opacity="0.5"/>"#), &["stop-opacity", "soft mask"]);
        bad(&g("", r#"<stop stop-color="currentColor"/>"#), &["stop-color", "currentColor"]);
        bad(&g("", r#"<stop stop-color="none"/>"#), &["stop-color"]);
        bad(&g("", r#"<stop id="s"/>"#), &["<stop>", "id"]);
        bad(&g("", r#"<stop stop-color="inherit"/>"#), &["stop-color", "inherit"]);
        bad(&g("", r#"<g/>"#), &["<g>", "<linearGradient>"]);
        bad(&g("", "text"), &["character data"]);
        bad(&g("", r#"<stop><stop/></stop>"#), &["<stop>"]);
        bad(&g("", &r#"<stop/>"#.repeat(257)), &["more than 256 stops"]);
        bad(&svg(&format!(r##"<radialGradient id="g" fr="0.1">{RB}</radialGradient><rect width="5" height="5" fill="url(#g)"/>"##)), &["fr"]);
        bad(&svg(&format!(r##"<radialGradient id="g" r="-1">{RB}</radialGradient><rect width="5" height="5" fill="url(#g)"/>"##)), &["r", "negative"]);
        bad(&svg(&format!(r##"<radialGradient id="g" fx="1.2">{RB}</radialGradient><rect width="5" height="5" fill="url(#g)"/>"##)), &["focal point", "inside"]);
        bad(&svg(r#"<stop/>"#), &["<stop>", "linearGradient"]);
        bad(&svg(r##"<rect id="g" width="1" height="1"/><rect width="5" height="5" fill="url(#g)"/>"##), &["fill", "names a <rect>", "not a gradient"]);
        bad(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><text fill="url(#g)">x</text>"##)), &["fill", "text", "gradient"]);
        bad(&svg(r#"<rect width="5" height="5" fill="red" stop-color="red"/>"#), &["stop-color", "<stop>"]);
        bad(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><use href="#g"/>"##)), &["names a <linearGradient>"]);
        bad(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><rect width="5" height="5" color="url(#g)"/>"##)), &["color", "paint server"]);
        bad(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><rect width="5" height="5" fill="url(#g) red"/>"##)), &["fallback"]);
        // A transform that overflows when combined with the box.
        bad(
            &svg(&format!(r##"<linearGradient id="g" gradientTransform="scale(1e300)">{RB}</linearGradient><rect width="5" height="5" fill="url(#g)"/>"##)),
            &["gradient", "out of range"],
        );
    }

    #[test]
    fn gradient_and_opacity_rules_combine() {
        // A gradient fill takes fill-opacity like a colour, and opacity on a gradient-filled shape that is only filled.
        let d = ok(&svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><rect width="5" height="5" fill="url(#g)" fill-opacity="0.5" opacity="0.5"/>"##)));
        assert_eq!((d.items[0].fill_op, d.items[0].stroke_op), (2500, OPAQUE));
        // Filled by a gradient and stroked still needs a transparency group for `opacity`.
        bad(
            &svg(&format!(r##"<linearGradient id="g">{RB}</linearGradient><rect width="5" height="5" fill="url(#g)" stroke="red" opacity="0.5"/>"##)),
            &["opacity", "transparency group"],
        );
    }
}
