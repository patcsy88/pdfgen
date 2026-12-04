//! Pixel checks of SVG output with Ghostscript: what a structure checker cannot see (a flipped y axis, the
//! viewBox mapping, arcs, caps, dashes, clipping, text anchors, blending).
//!
//! Every scene is one block 400 pt wide on a 595 x 842 pt page, rasterised at 72 dpi, so one pixel is one
//! point. The block's top-left corner is the pixel (50, 50), and a `0 0 100 100` viewBox maps one user unit to
//! 4 pixels: user `(x, y)` is the pixel `(50 + 4x, 50 + 4y)`. The pixels read are well inside or outside a
//! shape, never on an edge. Without `gs` the tests print a notice and pass; `PDFGEN_REQUIRE_GS=1` (CI) makes
//! a missing `gs` a failure.

#[path = "common/gs.rs"]
mod gs;

use gs::Raster;
use pdfgen_core::{Document, Font, Svg};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const PINK: [u8; 3] = [255, 204, 204];

/// Renders `<svg viewBox="0 0 100 100">body</svg>` 400 pt wide; `None` when `gs` is not installed.
fn scene(name: &str, body: &str) -> Option<Raster> {
    scene_with(name, r#"viewBox="0 0 100 100""#, body)
}

fn scene_with(name: &str, root_attrs: &str, body: &str) -> Option<Raster> {
    let src = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {root_attrs}>{body}</svg>"#);
    let mut d = Document::new();
    d.add_svg(Svg::parse(src.as_bytes()).unwrap_or_else(|e| panic!("{e}: {src}")), 400.0);
    let pdf = d.render().unwrap();
    gs::render(&pdf, &format!("svg_px_{name}"))
}

/// The pixel at user coordinates `(x, y)` of a `0 0 100 100` scene.
fn at(r: &Raster, x: f32, y: f32) -> [u8; 3] {
    r.px((50.0 + 4.0 * x) as usize, (50.0 + 4.0 * y) as usize)
}

fn close(p: [u8; 3], want: [u8; 3], tol: u8) -> bool {
    p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= tol)
}

#[track_caller]
fn assert_px(r: &Raster, x: f32, y: f32, want: [u8; 3], what: &str) {
    let got = at(r, x, y);
    assert_eq!(got, want, "{what}: user ({x}, {y}) is pixel ({}, {})", 50.0 + 4.0 * x, 50.0 + 4.0 * y);
}

/// Within 3 of `want` in every channel (blending and colour quantisation).
#[track_caller]
fn assert_near(r: &Raster, x: f32, y: f32, want: [u8; 3], what: &str) {
    let got = at(r, x, y);
    assert!(close(got, want, 3), "{what}: user ({x}, {y}) is {got:?}, expected about {want:?}");
}

#[test]
fn y_is_not_flipped() {
    let Some(r) = scene("y", r#"<rect x="10" y="10" width="20" height="20" fill="red"/><rect x="70" y="70" width="20" height="20" fill="blue"/>"#) else {
        return;
    };
    assert_px(&r, 20.0, 20.0, RED, "red square, top left");
    assert_px(&r, 20.0, 80.0, WHITE, "nothing mirrored to the bottom left");
    assert_px(&r, 80.0, 80.0, BLUE, "blue square, bottom right");
    assert_px(&r, 80.0, 20.0, WHITE, "nothing mirrored to the top right");
    assert_eq!(r.px(40, 40), WHITE, "outside the box");
}

#[test]
fn fill_rules() {
    let d = "M10 10 H90 V90 H10 Z M30 30 H70 V70 H30 Z";
    let Some(nz) = scene("nonzero", &format!(r#"<path d="{d}" fill="red"/>"#)) else { return };
    assert_px(&nz, 50.0, 50.0, RED, "non-zero fills the same-direction inner square");
    assert_px(&nz, 20.0, 50.0, RED, "ring");
    let Some(eo) = scene("evenodd", &format!(r#"<path d="{d}" fill="red" fill-rule="evenodd"/>"#)) else { return };
    assert_px(&eo, 50.0, 50.0, WHITE, "even-odd leaves a hole");
    assert_px(&eo, 20.0, 50.0, RED, "ring");
    // The rule is inherited, and a style declaration sets it too.
    let Some(inh) = scene("evenodd_inherited", &format!(r#"<g style="fill-rule:evenodd"><path d="{d}" fill="red"/></g>"#)) else { return };
    assert_px(&inh, 50.0, 50.0, WHITE, "inherited fill-rule");
}

#[test]
fn stroke_width_and_caps() {
    let line = |cap: &str| format!(r#"<path d="M30 50 H70" stroke="red" stroke-width="10" stroke-linecap="{cap}" fill="none"/>"#);
    let Some(butt) = scene("cap_butt", &line("butt")) else { return };
    assert_px(&butt, 50.0, 53.0, RED, "inside the width");
    assert_px(&butt, 50.0, 57.0, WHITE, "outside the width (half of 10 is 5)");
    assert_px(&butt, 50.0, 43.0, WHITE, "outside on the other side");
    assert_px(&butt, 27.0, 50.0, WHITE, "a butt cap stops at the end point");
    let Some(square) = scene("cap_square", &line("square")) else { return };
    assert_px(&square, 27.0, 50.0, RED, "a square cap extends by half the width");
    assert_px(&square, 22.0, 50.0, WHITE, "but no further");
    assert_px(&square, 25.5, 45.5, RED, "and has a corner");
    let Some(round) = scene("cap_round", &line("round")) else { return };
    assert_px(&round, 27.0, 50.0, RED, "a round cap extends by half the width");
    assert_px(&round, 25.5, 45.5, WHITE, "and has no corner");
    // A zero-length subpath with a round cap is a dot.
    let Some(dot) = scene("cap_dot", r#"<path d="M50 50 h0" stroke="red" stroke-width="20" stroke-linecap="round" fill="none"/>"#) else { return };
    assert_px(&dot, 50.0, 50.0, RED, "round dot");
    assert_px(&dot, 62.0, 50.0, WHITE, "dot radius is half the width");
}

#[test]
fn line_joins_and_miter_limit() {
    // A right angle with a 20 wide stroke: the outer corner square is (10, 20) to (20, 30).
    let join = |j: &str| format!(r#"<path d="M20 80 V30 H70" stroke="red" stroke-width="20" stroke-linejoin="{j}" fill="none"/>"#);
    let Some(miter) = scene("join_miter", &join("miter")) else { return };
    assert_px(&miter, 11.0, 21.0, RED, "miter fills the corner");
    let Some(bevel) = scene("join_bevel", &join("bevel")) else { return };
    assert_px(&bevel, 11.0, 21.0, WHITE, "bevel cuts the corner");
    assert_px(&bevel, 16.0, 26.0, RED, "but keeps the triangle between the corner and the join");
    let Some(round) = scene("join_round", &join("round")) else { return };
    assert_px(&round, 11.0, 21.0, WHITE, "round join cuts the corner");
    assert_px(&round, 14.0, 24.0, RED, "round join covers within the radius");

    // SVG's default miter limit is 4 (PDF's is 10). A 20 degree apex has a miter ratio of 1 / sin(10 deg) = 5.8:
    // bevelled by default, mitered with `stroke-miterlimit="10"`.
    let sharp = |attrs: &str| format!(r#"<path d="M39.4 90 L50 30 L60.6 90" stroke="red" stroke-width="4" fill="none" {attrs}/>"#);
    let Some(def) = scene("miter_default", &sharp("")) else { return };
    assert_px(&def, 50.0, 25.0, WHITE, "the miter is longer than 4 widths, so the join is bevelled");
    assert_px(&def, 50.0, 40.0, RED, "the stroke itself");
    let Some(ten) = scene("miter_10", &sharp(r#"stroke-miterlimit="10""#)) else { return };
    assert_px(&ten, 50.0, 25.0, RED, "a limit of 10 keeps the miter");
    // A 60 degree apex has a ratio of 2: mitered by default, bevelled with a limit of 1.5.
    let wide = |attrs: &str| format!(r#"<path d="M10 90 L50 20 L90 90" stroke="red" stroke-width="6" fill="none" {attrs}/>"#);
    let Some(w4) = scene("miter_wide", &wide("")) else { return };
    assert_px(&w4, 50.0, 16.0, RED, "ratio 2 is under the default limit 4");
    let Some(w15) = scene("miter_wide_1_5", &wide(r#"stroke-miterlimit="1.5""#)) else { return };
    assert_px(&w15, 50.0, 16.0, WHITE, "ratio 2 is over a limit of 1.5");
}

#[test]
fn dashes() {
    let line = |extra: &str| format!(r#"<path d="M0 50 H100" stroke="red" stroke-width="10" fill="none" {extra}/>"#);
    let Some(d) = scene("dash", &line(r#"stroke-dasharray="20 20""#)) else { return };
    assert_px(&d, 10.0, 50.0, RED, "first dash");
    assert_px(&d, 30.0, 50.0, WHITE, "first gap");
    assert_px(&d, 50.0, 50.0, RED, "second dash");
    assert_px(&d, 70.0, 50.0, WHITE, "second gap");
    let Some(off) = scene("dash_offset", &line(r#"stroke-dasharray="20 20" stroke-dashoffset="20""#)) else { return };
    assert_px(&off, 10.0, 50.0, WHITE, "the offset starts in the gap");
    assert_px(&off, 30.0, 50.0, RED, "then a dash");
    // An odd list is repeated: 30 10 30 becomes 30 10 30 30 10 30 (on, off, on, off, on, off).
    let Some(odd) = scene("dash_odd", &line(r#"stroke-dasharray="30 10 30""#)) else { return };
    assert_px(&odd, 15.0, 50.0, RED, "on 0..30");
    assert_px(&odd, 35.0, 50.0, WHITE, "off 30..40");
    assert_px(&odd, 55.0, 50.0, RED, "on 40..70");
    assert_px(&odd, 75.0, 50.0, WHITE, "off 70..100 (the repeated list's second 30)");
    assert_px(&odd, 95.0, 50.0, WHITE, "still off");
    // A single value is on and off by the same length; a group's value is inherited and `none` clears it.
    let Some(one) = scene("dash_one", &line(r#"stroke-dasharray="25""#)) else { return };
    assert_px(&one, 10.0, 50.0, RED, "on 0..25");
    assert_px(&one, 37.0, 50.0, WHITE, "off 25..50");
    assert_px(&one, 62.0, 50.0, RED, "on 50..75");
    let Some(none) = scene("dash_none", &format!(r#"<g stroke-dasharray="20 20">{}</g>"#, line(r#"stroke-dasharray="none""#))) else { return };
    assert_px(&none, 30.0, 50.0, RED, "none overrides the inherited dashes");
}

#[test]
fn transforms_and_use() {
    let Some(t) = scene("translate", r#"<g transform="translate(50 0)"><rect x="0" y="10" width="20" height="20" fill="red"/></g>"#) else { return };
    assert_px(&t, 60.0, 20.0, RED, "translated");
    assert_px(&t, 10.0, 20.0, WHITE, "not at the origin");
    // rotate(90 50 50): the rectangle x 60..80, y 45..55 turns about the centre to x 45..55, y 60..80.
    let Some(rot) = scene("rotate", r#"<g transform="rotate(90 50 50)"><rect x="60" y="45" width="20" height="10" fill="red"/></g>"#) else { return };
    assert_px(&rot, 50.0, 70.0, RED, "rotated");
    assert_px(&rot, 70.0, 50.0, WHITE, "not where it started");
    assert_px(&rot, 50.0, 30.0, WHITE, "and not the opposite way");
    // Nested transforms apply outermost first: scale(2) of translate(5 5) puts the 10 x 10 rect at 10..30.
    let Some(nest) = scene("nested", r#"<g transform="scale(2)"><g transform="translate(5 5)"><rect width="10" height="10" fill="red"/></g></g>"#) else { return };
    assert_px(&nest, 20.0, 20.0, RED, "scale then translate");
    assert_px(&nest, 8.0, 8.0, WHITE, "before the translated origin");
    assert_px(&nest, 40.0, 40.0, WHITE, "after the scaled rect");
    // skewX(45): the point (x, y) goes to (x + y, y); a rect at x 0..20, y 40..60 reaches x 50..70 at y 50.
    let Some(skew) = scene("skew", r#"<rect x="0" y="40" width="20" height="20" fill="red" transform="skewX(45)"/>"#) else { return };
    assert_px(&skew, 60.0, 50.0, RED, "skewed right");
    assert_px(&skew, 10.0, 50.0, WHITE, "gone from where it was");
    // `use` with x, y and inherited paint.
    let Some(u) = scene(
        "use",
        r##"<defs><rect id="r" width="20" height="20"/></defs><use href="#r" x="60" y="10" fill="blue"/><use href="#r" x="10" y="60" fill="red" transform="translate(0 -10)"/>"##,
    ) else {
        return;
    };
    assert_px(&u, 70.0, 20.0, BLUE, "use with x and y, fill inherited from the use");
    assert_px(&u, 20.0, 60.0, RED, "use with its own transform first, then x and y");
    assert_px(&u, 20.0, 20.0, WHITE, "the defs draw nothing in place");
}

#[test]
fn view_box_origin_and_scale() {
    // viewBox "50 50 100 100": user (60, 60) is 10 units from the box corner.
    let Some(r) = scene_with("vb_origin", r#"viewBox="50 50 100 100""#, r#"<rect x="60" y="60" width="20" height="20" fill="red"/><rect x="0" y="0" width="40" height="40" fill="blue"/>"#) else { return };
    assert_px(&r, 20.0, 20.0, RED, "viewBox-relative");
    assert_px(&r, 5.0, 5.0, WHITE, "outside the viewBox (the blue rect is out of view)");
    // Different units: the box is the same 400 pt, the 10-unit viewBox fills it.
    let Some(r) = scene_with("vb_units", r#"width="50mm" height="50mm" viewBox="0 0 10 10""#, r#"<rect x="0" y="0" width="5" height="5" fill="red"/>"#) else { return };
    assert_eq!(r.px(150, 150), RED);
    assert_eq!(r.px(350, 150), WHITE);
    assert_eq!(r.px(150, 350), WHITE);
}

#[test]
fn preserve_aspect_ratio_and_the_viewport_clip() {
    // A 100 x 50 viewBox in a square box: a pink background far larger than the viewBox, a red rectangle in its
    // top-left corner and a blue one in its bottom-right corner.
    let body = r##"<rect x="-50" y="-50" width="200" height="150" fill="#fcc"/><rect x="0" y="0" width="20" height="10" fill="red"/><rect x="80" y="40" width="20" height="10" fill="blue"/>"##;
    let pink = |p: [u8; 3]| close(p, PINK, 2);
    // meet, centred: scale 4; the viewBox is 400 x 200 pt in the middle of the 400 x 400 box (y 150 to 350).
    let Some(meet) = scene_with("par_meet", r#"width="100" height="100" viewBox="0 0 100 50""#, body) else { return };
    assert_eq!(meet.px(60, 160), RED, "top-left of the viewBox");
    assert_eq!(meet.px(440, 330), BLUE, "bottom-right of the viewBox");
    // The pink background is clipped to the box, not to the viewBox: it reaches the top and bottom of the box.
    assert!(pink(meet.px(250, 60)), "{:?}", meet.px(250, 60));
    assert!(pink(meet.px(250, 440)), "{:?}", meet.px(250, 440));
    for (x, y) in [(45, 250), (455, 250), (250, 45), (250, 455), (10, 10), (590, 400), (300, 600)] {
        assert_eq!(meet.px(x, y), WHITE, "outside the box at ({x}, {y})");
    }
    // slice, centred: scale 8; only viewBox x 25..75 shows, so the red and blue rects are cropped away.
    let Some(slice) = scene_with("par_slice", r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMidYMid slice""#, body) else { return };
    assert!(pink(slice.px(250, 250)));
    assert!(pink(slice.px(60, 60)), "the red rect is cropped away: {:?}", slice.px(60, 60));
    assert!(pink(slice.px(440, 440)), "the blue rect is cropped away: {:?}", slice.px(440, 440));
    for (x, y) in [(30, 250), (470, 250), (250, 30), (250, 470)] {
        assert_eq!(slice.px(x, y), WHITE, "the clip is the box, not the viewBox: ({x}, {y})");
    }
    // xMinYMin slice shows the top-left corner at scale 8: the red rect (x 0..20, y 0..10) is 160 x 80 px.
    let Some(min) = scene_with("par_slice_min", r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMinYMin slice""#, body) else { return };
    assert_eq!(min.px(100, 80), RED);
    assert!(pink(min.px(100, 170)));
    // none stretches: x scale 4, y scale 8: the blue rect (x 80..100, y 40..50) is the bottom-right 80 x 80 px.
    let Some(none) = scene_with("par_none", r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="none""#, body) else { return };
    assert_eq!(none.px(420, 420), BLUE);
    assert!(pink(none.px(420, 300)));
}

#[test]
fn arcs() {
    let Some(arc) = scene("arcs", r#"<path d="M10 50 A40 40 0 0 1 90 50 A40 40 0 0 1 10 50 Z" fill="red"/>"#) else { return };
    assert_px(&arc, 50.0, 50.0, RED, "centre");
    assert_px(&arc, 50.0, 14.0, RED, "inside the top (radius 40)");
    assert_px(&arc, 50.0, 6.0, WHITE, "outside the top");
    assert_px(&arc, 86.0, 50.0, RED, "inside the right");
    assert_px(&arc, 94.0, 50.0, WHITE, "outside the right");
    assert_px(&arc, 77.0, 77.0, RED, "diagonal inside (distance 38.2)");
    assert_px(&arc, 82.0, 82.0, WHITE, "diagonal outside (distance 45.3)");
    // Radii too small are scaled up to the half circle through the top (sweep 1 from left to right).
    let Some(small) = scene("arc_small_radii", r#"<path d="M10 50 A1 1 0 0 1 90 50" fill="red"/>"#) else { return };
    assert_px(&small, 50.0, 30.0, RED, "the half circle is above the chord");
    assert_px(&small, 50.0, 70.0, WHITE, "and nothing below it");
    // The four arcs of radius 25 between (30, 50) and (70, 50), closed by the chord: the circle centres are 15
    // above (50, 35) or below (50, 65) the chord.
    let flags = |large: u8, sweep: u8| format!(r#"<path d="M30 50 A25 25 0 {large} {sweep} 70 50 Z" fill="red"/>"#);
    let Some(a) = scene("arc_flags_0_0", &flags(0, 0)) else { return };
    assert_px(&a, 50.0, 57.0, RED, "small arc, sweep 0: the segment below the chord");
    assert_px(&a, 50.0, 43.0, WHITE, "small arc, sweep 0: nothing above it");
    assert_px(&a, 50.0, 70.0, WHITE, "small arc, sweep 0: nothing far below it");
    let Some(b) = scene("arc_flags_0_1", &flags(0, 1)) else { return };
    assert_px(&b, 50.0, 43.0, RED, "small arc, sweep 1: the segment above the chord");
    assert_px(&b, 50.0, 57.0, WHITE, "small arc, sweep 1: nothing below it");
    let Some(c) = scene("arc_flags_1_0", &flags(1, 0)) else { return };
    assert_px(&c, 50.0, 70.0, RED, "large arc, sweep 0: the big part below the chord");
    assert_px(&c, 50.0, 85.0, RED, "large arc, sweep 0: down to the bottom of its circle");
    assert_px(&c, 50.0, 43.0, WHITE, "large arc, sweep 0: nothing above the chord");
    let Some(d) = scene("arc_flags_1_1", &flags(1, 1)) else { return };
    assert_px(&d, 50.0, 30.0, RED, "large arc, sweep 1: the big part above the chord");
    assert_px(&d, 50.0, 57.0, WHITE, "large arc, sweep 1: nothing below the chord");
    // A rotated ellipse arc: a quarter of an ellipse with its axes turned 90 degrees keeps the endpoints.
    let Some(e) = scene("arc_rotated", r#"<path d="M20 50 A40 20 90 0 1 60 50 L60 90 L20 90 Z" fill="red"/>"#) else { return };
    assert_px(&e, 40.0, 80.0, RED, "the rectangle below the arc");
}

#[test]
fn basic_shapes() {
    let Some(sh) = scene(
        "shapes",
        r#"<circle cx="25" cy="25" r="20" fill="red"/><ellipse cx="75" cy="25" rx="20" ry="10" fill="blue"/><rect x="10" y="55" width="80" height="40" rx="20" fill="red"/>"#,
    ) else {
        return;
    };
    assert_px(&sh, 25.0, 25.0, RED, "circle centre");
    assert_px(&sh, 38.0, 38.0, RED, "circle inside at 45 degrees (distance 18.4)");
    assert_px(&sh, 42.0, 42.0, WHITE, "circle outside at 45 degrees (distance 24)");
    assert_px(&sh, 75.0, 25.0, BLUE, "ellipse centre");
    assert_px(&sh, 75.0, 33.0, BLUE, "inside the ellipse vertically");
    assert_px(&sh, 75.0, 38.0, WHITE, "outside it vertically");
    assert_px(&sh, 92.0, 25.0, BLUE, "inside it horizontally");
    assert_px(&sh, 98.0, 25.0, WHITE, "outside it horizontally");
    assert_px(&sh, 50.0, 75.0, RED, "rounded rect middle");
    assert_px(&sh, 11.0, 56.0, WHITE, "the corner of the bounding box is cut by the rounding");
    assert_px(&sh, 20.0, 60.0, RED, "inside the corner arc (18 from its centre (30, 75), radius 20)");
    let Some(r) = scene(
        "poly",
        r#"<polygon points="10,10 90,10 50,90" fill="red"/><polyline points="10,95 90,95" stroke="blue" stroke-width="6" fill="none"/><polyline points="60,60 90,60 90,80" fill="red"/>"#,
    ) else {
        return;
    };
    assert_px(&r, 50.0, 30.0, RED, "triangle inside");
    assert_px(&r, 15.0, 70.0, WHITE, "triangle outside, bottom left");
    assert_px(&r, 50.0, 95.0, BLUE, "polyline stroke");
    assert_px(&r, 85.0, 65.0, RED, "a polyline's fill is closed implicitly");
    assert_px(&r, 65.0, 75.0, WHITE, "and only by the straight edge back to its start");
}

#[test]
fn text_is_upright_on_its_baseline_and_anchored() {
    // "L" has its stem on the left and its bar at the bottom: upside down or mirrored it would not.
    let Some(l) = scene("text_upright", r#"<text x="30" y="80" font-size="60" fill="black">L</text>"#) else { return };
    let (x0, y0, x1, y1) = l.ink_bounds(50, 50, 450, 450).expect("the text draws");
    // The baseline is user y 80 = pixel 370; Helvetica's cap height is 0.718 em = 43 units.
    assert!((365..=372).contains(&y1), "baseline at the bottom of the L: {y1}");
    assert!((y1 - y0) as f32 > 0.6 * 60.0 * 4.0 * 0.718, "cap height: {}", y1 - y0);
    let row = |y: usize| (x0..=x1).filter(|&x| l.ink(x, y)).count();
    let (top, bottom) = (row(y0 + 4), row(y1 - 4));
    assert!(bottom > 2 * top, "the bar at the bottom is wider than the stem at the top: {bottom} vs {top}");
    // The text starts at x = 30 (pixel 170) plus the glyph's left bearing.
    assert!((168..=200).contains(&x0), "start of the text at the x position: {x0}");

    // Anchors: Courier is 0.6 em wide, so "HHH" at 20 is 36 units = 144 px wide; x = 50 is pixel 250.
    let ink_x = |anchor: &str, name: &str| -> Option<(usize, usize)> {
        let s = scene(name, &format!(r#"<text x="50" y="60" font-family="Courier" font-size="20" text-anchor="{anchor}">HHH</text>"#))?;
        let (a, _, b, _) = s.ink_bounds(50, 50, 450, 450).expect("the text draws");
        Some((a, b))
    };
    let Some((a, b)) = ink_x("start", "text_start") else { return };
    assert!((248..=262).contains(&a) && (385..=400).contains(&b), "start: {a}..{b}");
    let (a, b) = ink_x("middle", "text_middle").unwrap();
    assert!((175..=190).contains(&a) && (310..=325).contains(&b), "middle: {a}..{b}");
    let (a, b) = ink_x("end", "text_end").unwrap();
    assert!((100..=118).contains(&a) && (238..=252).contains(&b), "end: {a}..{b}");
}

#[test]
fn text_faces_and_colour() {
    let Some(s) = scene("text_paint", r#"<text x="10" y="40" font-size="40" fill="red" font-weight="bold">I</text><text x="10" y="90" font-size="40" fill="blue" font-family="monospace">I</text>"#) else { return };
    let top = s.ink_bounds(50, 50, 450, 250).unwrap();
    let bottom = s.ink_bounds(50, 250, 450, 450).unwrap();
    let mid = |b: (usize, usize, usize, usize)| {
        let y = (b.1 + b.3) / 2;
        let x = (b.0..=b.2).find(|&x| s.ink(x, y)).unwrap();
        s.px(x, y)
    };
    assert_eq!(mid(top), RED);
    assert_eq!(mid(bottom), BLUE);
    // Courier's "I" has serifs: it is wider than the bold sans "I".
    let w = |b: (usize, usize, usize, usize)| b.2 - b.0;
    assert!(w(bottom) > w(top), "monospace I (with serifs) is wider than the bold sans I: {} vs {}", w(bottom), w(top));
}

#[test]
fn opacity_blends() {
    // Fill opacity: 50 % red over white.
    let Some(f) = scene("op_fill", r#"<rect x="20" y="20" width="60" height="60" fill="red" fill-opacity="0.5"/>"#) else { return };
    assert_near(&f, 50.0, 50.0, [255, 127, 127], "half red");
    assert_px(&f, 5.0, 5.0, WHITE, "outside");
    // Stroke opacity: 50 % blue over white.
    let Some(s) = scene("op_stroke", r#"<rect x="30" y="30" width="40" height="40" fill="none" stroke="blue" stroke-width="10" stroke-opacity="0.5"/>"#) else { return };
    assert_near(&s, 30.0, 50.0, [127, 127, 255], "half blue stroke");
    assert_px(&s, 50.0, 50.0, WHITE, "no fill");
    // `opacity` on a shape that paints only a fill multiplies fill-opacity.
    let Some(o) = scene("op_opacity", r#"<rect x="20" y="20" width="60" height="60" fill="red" opacity="0.5" fill-opacity="0.5"/>"#) else { return };
    assert_near(&o, 50.0, 50.0, [255, 191, 191], "a quarter red");
    // Fill and stroke both translucent: SVG paints the stroke over the fill, so where they overlap the stroke
    // is blended with the red already there, not knocked out of it (as a PDF `B` operator would).
    let Some(fs) = scene(
        "op_fill_stroke",
        r#"<rect x="30" y="30" width="40" height="40" fill="red" fill-opacity="0.5" stroke="blue" stroke-opacity="0.5" stroke-width="20"/>"#,
    ) else {
        return;
    };
    assert_near(&fs, 50.0, 50.0, [255, 127, 127], "fill only");
    assert_near(&fs, 35.0, 50.0, [127, 63, 191], "stroke over the fill (inner half of the stroke)");
    assert_near(&fs, 25.0, 50.0, [127, 127, 255], "stroke over white (outer half)");
    // Distinct pairs on one page, and the same pair twice.
    let Some(m) = scene(
        "op_many",
        r#"<rect x="0" y="0" width="30" height="30" fill="red" fill-opacity="0.5"/><rect x="40" y="0" width="30" height="30" fill="red" fill-opacity="0.25"/><rect x="0" y="40" width="30" height="30" fill="red" fill-opacity="0.5"/>"#,
    ) else {
        return;
    };
    assert_near(&m, 15.0, 15.0, [255, 127, 127], "first pair");
    assert_near(&m, 55.0, 15.0, [255, 191, 191], "second pair");
    assert_near(&m, 15.0, 55.0, [255, 127, 127], "first pair again");
    // Text is translucent too: half-transparent white over blue is about (127, 127, 255).
    let Some(t) = scene("op_text", r#"<rect x="0" y="0" width="100" height="100" fill="blue"/><text x="10" y="80" font-size="80" fill="white" fill-opacity="0.5">I</text>"#) else { return };
    let found = (50..450).any(|x| close(t.px(x, 250), [127, 127, 255], 3));
    assert!(found, "half-transparent white text over blue");
    assert_eq!(t.px(55, 55), BLUE);
}

#[test]
fn clipping_keeps_drawing_off_the_page_and_other_blocks() {
    // A shape far outside the viewBox must not reach the text below the block or the page margins.
    let mut d = Document::new();
    let big = r#"<svg viewBox="0 0 100 100"><rect x="-30000" y="-30000" width="60000" height="60000" fill="red"/><rect x="0" y="0" width="100" height="100" fill="blue"/></svg>"#;
    d.add_svg(Svg::parse(big.as_bytes()).unwrap(), 100.0);
    d.add_text("below", Font::Helvetica, 12.0);
    let Some(r) = gs::render(&d.render().unwrap(), "svg_px_clip_page") else { return };
    // The block is 100 x 100 at (50, 50) top-left: blue inside, white around it (red would flood the page).
    assert_eq!(r.px(100, 100), BLUE);
    assert_eq!(r.px(30, 100), WHITE);
    assert_eq!(r.px(300, 100), WHITE);
    assert_eq!(r.px(100, 30), WHITE);
    assert_eq!(r.px(100, 600), WHITE);
}

#[test]
fn colours() {
    let Some(r) = scene(
        "colours",
        r##"<rect x="0" y="0" width="20" height="20" fill="#0f0"/><rect x="25" y="0" width="20" height="20" fill="rgb(255,128,0)"/><rect x="50" y="0" width="20" height="20" fill="rgb(0%,100%,0%)"/><rect x="75" y="0" width="20" height="20" fill="steelblue"/><g color="#123456"><rect x="0" y="30" width="20" height="20" fill="currentColor"/></g>"##,
    ) else {
        return;
    };
    assert_near(&r, 10.0, 10.0, [0, 255, 0], "#0f0");
    assert_near(&r, 35.0, 10.0, [255, 128, 0], "rgb()");
    assert_near(&r, 60.0, 10.0, [0, 255, 0], "percentages");
    assert_near(&r, 85.0, 10.0, [70, 130, 180], "keyword");
    assert_near(&r, 10.0, 40.0, [0x12, 0x34, 0x56], "currentColor");
}

#[test]
fn clip_paths() {
    // A square clipped to a circle: the centre shows, a corner of the square outside the circle does not.
    let Some(r) = scene(
        "clip_circle",
        r##"<clipPath id="c"><circle cx="50" cy="50" r="20"/></clipPath><rect x="10" y="10" width="80" height="80" fill="red" clip-path="url(#c)"/>"##,
    ) else {
        return;
    };
    assert_px(&r, 50.0, 50.0, RED, "inside the circle");
    assert_px(&r, 20.0, 20.0, WHITE, "inside the square, outside the circle");
    assert_px(&r, 50.0, 80.0, WHITE, "below the circle");

    // The clip rule, not the fill rule, decides a hole.
    let d = "M20 20 H80 V80 H20 Z M40 40 H60 V60 H40 Z";
    let clipped = |name: &str, rule: &str| scene(name, &format!(r##"<clipPath id="c"><path d="{d}" clip-rule="{rule}"/></clipPath><rect width="100" height="100" fill="red" fill-rule="nonzero" clip-path="url(#c)"/>"##));
    let Some(nz) = clipped("clip_nonzero", "nonzero") else { return };
    assert_px(&nz, 50.0, 50.0, RED, "non-zero clip has no hole");
    let Some(eo) = clipped("clip_evenodd", "evenodd") else { return };
    assert_px(&eo, 50.0, 50.0, WHITE, "even-odd clip has a hole");
    assert_px(&eo, 30.0, 50.0, RED, "ring of the even-odd clip");
    assert_px(&eo, 10.0, 50.0, WHITE, "outside the clip");

    // The clip lives in the user space of the clipped element, its transform included.
    let Some(sp) = scene(
        "clip_space",
        r##"<clipPath id="c"><rect width="20" height="20"/></clipPath><rect width="40" height="40" fill="blue" transform="translate(60 60)" clip-path="url(#c)"/>"##,
    ) else {
        return;
    };
    assert_px(&sp, 70.0, 70.0, BLUE, "inside the moved clip");
    assert_px(&sp, 90.0, 90.0, WHITE, "inside the rect, outside the clip");
    assert_px(&sp, 10.0, 10.0, WHITE, "the clip did not stay at the origin");

    // A group clip and an element clip intersect.
    let Some(n) = scene(
        "clip_nested",
        r##"<clipPath id="a"><rect width="60" height="100"/></clipPath><clipPath id="b"><rect x="40" width="60" height="100"/></clipPath>
            <g clip-path="url(#a)"><rect width="100" height="100" fill="red" clip-path="url(#b)"/></g>"##,
    ) else {
        return;
    };
    assert_px(&n, 50.0, 50.0, RED, "in both clips");
    assert_px(&n, 20.0, 50.0, WHITE, "only in the group's clip");
    assert_px(&n, 80.0, 50.0, WHITE, "only in the element's clip");

    // A clipped stroke and clipped text are cut too.
    let Some(s) = scene(
        "clip_stroke",
        r##"<clipPath id="c"><rect width="50" height="100"/></clipPath><path d="M10 50 H90" stroke="red" stroke-width="10" clip-path="url(#c)"/>"##,
    ) else {
        return;
    };
    assert_px(&s, 30.0, 50.0, RED, "stroke inside the clip");
    assert_px(&s, 70.0, 50.0, WHITE, "stroke outside the clip");
}

const RB: &str = r##"<stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>"##;

/// `p` is within `tol` of `want` in every channel.
#[track_caller]
fn assert_within(p: [u8; 3], want: [u8; 3], tol: u8, what: &str) {
    assert!(close(p, want, tol), "{what}: {p:?}, expected about {want:?}");
}

#[test]
fn linear_gradients_run_from_the_first_to_the_last_stop() {
    let Some(r) = scene("grad_linear", &format!(r##"<linearGradient id="g">{RB}</linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"##)) else {
        return;
    };
    assert_within(at(&r, 11.0, 50.0), [250, 0, 5], 12, "left edge is red");
    assert_within(at(&r, 50.0, 50.0), [127, 0, 127], 12, "the middle is half way");
    assert_within(at(&r, 89.0, 50.0), [5, 0, 250], 12, "right edge is blue");
    assert_within(at(&r, 50.0, 15.0), at(&r, 50.0, 85.0), 3, "a horizontal gradient is constant down a column");
    assert_px(&r, 5.0, 50.0, WHITE, "nothing outside the shape");
}

#[test]
fn bounding_box_and_user_space_units_differ_where_the_gradient_starts() {
    let rect = r##"<rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"##;
    let Some(bb) = scene("grad_bbox", &format!(r##"<linearGradient id="g">{RB}</linearGradient>{rect}"##)) else { return };
    let Some(us) = scene("grad_user", &format!(r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" x2="100">{RB}</linearGradient>{rect}"##)) else { return };
    // The box starts at x = 10; the user-space gradient is already 10 % along there and 90 % at x = 90.
    assert_within(at(&bb, 11.0, 50.0), [250, 0, 5], 12, "bounding box: pure red at the left edge");
    assert_within(at(&us, 11.0, 50.0), [230, 0, 25], 14, "user space: 11 % along");
    assert_within(at(&us, 89.0, 50.0), [28, 0, 227], 14, "user space: 89 % along");
}

#[test]
fn a_gradient_transform_turns_the_gradient() {
    let Some(r) = scene(
        "grad_rotate",
        &format!(r##"<linearGradient id="g" gradientTransform="rotate(90 0.5 0.5)">{RB}</linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 50.0, 11.0), [250, 0, 5], 12, "top is red");
    assert_within(at(&r, 50.0, 89.0), [5, 0, 250], 12, "bottom is blue");
    assert_within(at(&r, 15.0, 50.0), at(&r, 85.0, 50.0), 3, "constant along a row");
}

#[test]
fn radial_gradients_start_at_the_centre() {
    let Some(r) = scene(
        "grad_radial",
        &format!(r##"<radialGradient id="g">{RB}</radialGradient><circle cx="50" cy="50" r="40" fill="url(#g)"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 50.0, 50.0), [255, 0, 0], 10, "the centre is the first stop");
    assert_within(at(&r, 70.0, 50.0), [127, 0, 127], 16, "half the radius is half way");
    assert_within(at(&r, 50.0, 88.0), [10, 0, 245], 22, "near the edge is the last stop");
    assert_px(&r, 5.0, 5.0, WHITE, "outside the circle");
}

#[test]
fn a_focal_point_moves_the_start_of_a_radial_gradient() {
    let Some(r) = scene(
        "grad_focal",
        &format!(r##"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="40" fx="30" fy="50">{RB}</radialGradient><circle cx="50" cy="50" r="40" fill="url(#g)"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 31.0, 50.0), [255, 0, 0], 20, "red at the focal point");
    // Beyond the focal point the colours bunch up on the far side and spread out on the near side.
    let near = at(&r, 14.0, 50.0);
    let far = at(&r, 86.0, 50.0);
    assert!(near[0] > far[0] && far[2] > near[2], "{near:?} {far:?}");
}

#[test]
fn a_stroke_can_be_a_gradient() {
    let Some(r) = scene(
        "grad_stroke",
        &format!(r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="10" x2="90">{RB}</linearGradient><path d="M10 50 H90" stroke="url(#g)" stroke-width="10" fill="none"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 14.0, 50.0), [242, 0, 13], 14, "stroke starts red");
    assert_within(at(&r, 86.0, 50.0), [13, 0, 242], 14, "stroke ends blue");
    assert_px(&r, 50.0, 60.0, WHITE, "outside the stroke");
}

#[test]
fn equal_offsets_make_a_hard_edge() {
    let Some(r) = scene(
        "grad_hard",
        r##"<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="red"/><stop offset="0.5" stop-color="blue"/><stop offset="1" stop-color="blue"/></linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"##,
    ) else {
        return;
    };
    assert_within(at(&r, 49.0, 50.0), [255, 0, 0], 4, "just before the edge");
    assert_within(at(&r, 51.0, 50.0), [0, 0, 255], 4, "just after the edge");
    assert_within(at(&r, 12.0, 50.0), [255, 0, 0], 4, "flat red before it");
}

#[test]
fn three_stops_pass_through_the_middle_colour() {
    let Some(r) = scene(
        "grad_three",
        r##"<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"##,
    ) else {
        return;
    };
    assert_within(at(&r, 50.0, 50.0), [0, 255, 0], 12, "the middle stop");
    assert_within(at(&r, 30.0, 50.0), [127, 127, 0], 16, "half way to it");
}

#[test]
fn a_gradient_follows_the_transform_of_its_element() {
    // The same gradient on a rect that a group moves and scales: the gradient moves with it.
    let Some(r) = scene(
        "grad_transformed",
        &format!(r##"<linearGradient id="g">{RB}</linearGradient><g transform="translate(40 20) scale(0.5)"><rect x="0" y="0" width="100" height="100" fill="url(#g)"/></g>"##),
    ) else {
        return;
    };
    // The rect now covers x 40 to 90 and y 20 to 70.
    assert_within(at(&r, 41.0, 40.0), [250, 0, 5], 14, "left edge of the moved rect");
    assert_within(at(&r, 89.0, 40.0), [5, 0, 250], 14, "right edge of the moved rect");
    assert_px(&r, 20.0, 40.0, WHITE, "nothing where the rect was");
}

#[test]
fn a_gradient_takes_fill_opacity() {
    let Some(r) = scene(
        "grad_opacity",
        &format!(r##"<linearGradient id="g">{RB}</linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)" fill-opacity="0.5"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 11.0, 50.0), [255, 128, 128], 14, "half red over white");
    assert_within(at(&r, 89.0, 50.0), [128, 128, 255], 14, "half blue over white");
}

#[test]
fn a_gradient_is_clipped_like_any_fill() {
    let Some(r) = scene(
        "grad_clipped",
        &format!(r##"<linearGradient id="g">{RB}</linearGradient><clipPath id="c"><rect width="50" height="100"/></clipPath><rect x="10" y="10" width="80" height="80" fill="url(#g)" clip-path="url(#c)"/>"##),
    ) else {
        return;
    };
    assert_within(at(&r, 30.0, 50.0), [191, 0, 64], 16, "inside the clip");
    assert_px(&r, 70.0, 50.0, WHITE, "outside the clip");
}
