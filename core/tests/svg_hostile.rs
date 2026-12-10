//! Hostile SVG input: every case must finish inside a time budget and a memory ceiling the test sets.
//!
//! This binary counts allocations (a global allocator that tracks the live and peak bytes), so the memory
//! checks are real. The counters are global, so every test holds `serial()` for its whole body (a test that
//! builds a large input would otherwise be counted in another test's peak) and the tests run one at a time.

use lopdf::content::Content;
use lopdf::Object;
use pdfgen_core::{
    Document, Error, HtmlOptions, Limits, Svg, MAX_DOCUMENT_SVG_CLIP_SEGMENTS, MAX_DOCUMENT_SVG_ELEMENTS, MAX_DOCUMENT_SVG_SEGMENTS,
    MAX_SVG_BYTES, MAX_SVG_DEPTH, MAX_SVG_ELEMENTS, MAX_SVG_SEGMENTS,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(n: usize) {
    let now = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: every method forwards to `System` unchanged and only adds to counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            grow(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            grow(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = System.realloc(p, l, new);
        if !q.is_null() {
            LIVE.fetch_sub(l.size(), Relaxed);
            grow(new);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

static LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    /// How many `serial()` guards this thread holds, so a test that holds one for its whole body can still call
    /// `measure`.
    static HELD: Cell<usize> = const { Cell::new(0) };
}

/// Holds `LOCK` while alive; taking it again on the same thread is free.
struct Serial {
    _lock: Option<MutexGuard<'static, ()>>,
}

impl Drop for Serial {
    fn drop(&mut self) {
        HELD.with(|h| h.set(h.get() - 1));
    }
}

fn serial() -> Serial {
    let outer = HELD.with(|h| {
        h.set(h.get() + 1);
        h.get() == 1
    });
    Serial { _lock: outer.then(|| LOCK.lock().unwrap_or_else(|e| e.into_inner())) }
}

const MIB: usize = 1 << 20;

/// Runs `f` alone and returns its result, how long it took and the most memory it held above what was live
/// before it started.
fn measure<T>(f: impl FnOnce() -> T) -> (T, Duration, usize) {
    let _g = serial();
    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    let t = Instant::now();
    let r = f();
    let took = t.elapsed();
    (r, took, PEAK.load(Relaxed).saturating_sub(base))
}

/// Parses `src`, expecting a `BadSvg` whose message contains every fragment of `want`, within `secs` seconds
/// and `ceiling` bytes.
#[track_caller]
fn rejects(src: &[u8], want: &[&str], secs: u64, ceiling: usize) {
    let (r, took, peak) = measure(|| Svg::parse(src));
    match r {
        Err(Error::BadSvg(m)) => {
            for w in want {
                assert!(m.contains(w), "`{m}` lacks `{w}`");
            }
        }
        Err(e) => panic!("{e:?} is not BadSvg"),
        Ok(_) => panic!("accepted a hostile document"),
    }
    assert!(took < Duration::from_secs(secs), "took {took:?}, over {secs} s");
    assert!(peak < ceiling, "used {} MiB, over {} MiB", peak / MIB, ceiling / MIB);
}

fn svg(body: &str) -> String {
    format!(r#"<svg viewBox="0 0 100 100">{body}</svg>"#)
}

/// `levels` of groups, each holding `fan` uses of the level below: `fan`^`levels` rectangles if expanded.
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
fn a_use_chain_of_a_billion_shapes_fails_at_the_element_limit() {
    let _serial = serial();
    // 10^9 rectangles if expanded, from about 600 bytes.
    let s = bomb(9, 10);
    assert!(s.len() < 2000);
    rejects(s.as_bytes(), &["elements after use expansion", &MAX_SVG_ELEMENTS.to_string()], 10, 64 * MIB);
    // Wide rather than deep: 3 levels of 1000.
    rejects(bomb(3, 1000).as_bytes(), &["elements after use expansion"], 10, 64 * MIB);
    // Deeper than the depth limit: the depth error wins before the count does.
    rejects(bomb(20, 10).as_bytes(), &["deeper than 32"], 10, 64 * MIB);
}

#[test]
fn a_use_cycle_fails_at_once() {
    let _serial = serial();
    rejects(svg(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##).as_bytes(), &["cycle"], 5, 16 * MIB);
    rejects(svg(r##"<use id="a" href="#a"/>"##).as_bytes(), &["cycle"], 5, 16 * MIB);
}

#[test]
fn deep_nesting_is_rejected_without_overflowing_the_stack() {
    let _serial = serial();
    for n in [33usize, 1000, 100_000, 1_000_000] {
        let doc = format!(r#"<svg viewBox="0 0 1 1">{}{}</svg>"#, "<g>".repeat(n), "</g>".repeat(n));
        rejects(doc.as_bytes(), &["32"], 5, 32 * MIB);
    }
    // Unclosed, and nested with attributes.
    let doc = format!(r#"<svg viewBox="0 0 1 1">{}"#, r#"<g fill="red" transform="scale(1)">"#.repeat(200_000));
    rejects(doc.as_bytes(), &["32"], 5, 32 * MIB);
    // Exactly the limit is fine.
    let ok = format!(r#"<svg viewBox="0 0 1 1">{}{}</svg>"#, "<g>".repeat(MAX_SVG_DEPTH - 1), "</g>".repeat(MAX_SVG_DEPTH - 1));
    assert!(measure(|| Svg::parse(ok.as_bytes())).0.is_ok());
}

#[test]
fn many_elements_fail_at_the_element_limit() {
    let _serial = serial();
    // 8 MiB of `<g/>`: 4 bytes each, 2 million elements.
    let doc = format!(r#"<svg viewBox="0 0 1 1">{}</svg>"#, "<g/>".repeat(MAX_SVG_BYTES / 4 - 100));
    assert!(doc.len() < MAX_SVG_BYTES);
    rejects(doc.as_bytes(), &["more than 100000 elements"], 5, 64 * MIB);
    // At the limit it parses (the root and 99 999 shapes).
    let ok = format!(r#"<svg viewBox="0 0 1 1">{}</svg>"#, "<g/>".repeat(MAX_SVG_ELEMENTS - 1));
    assert!(measure(|| Svg::parse(ok.as_bytes())).0.is_ok());
}

#[test]
fn a_path_of_one_byte_apart_segments_fails_at_the_segment_limit() {
    let _serial = serial();
    // 8 MiB of `M0 0` (4 bytes, one segment each) is 2 million segments.
    let d = "M0 0".repeat(MAX_SVG_BYTES / 4 - 200);
    let doc = format!(r#"<svg viewBox="0 0 1 1"><path d="{d}"/></svg>"#);
    assert!(doc.len() < MAX_SVG_BYTES);
    rejects(doc.as_bytes(), &["path", "segments"], 10, 256 * MIB);
    // Two paths together pass it, though each is under it.
    let half = "M0 0".repeat(MAX_SVG_SEGMENTS / 2 + 1000);
    let doc = format!(r#"<svg viewBox="0 0 1 1"><path d="{half}"/><path d="{half}"/></svg>"#);
    rejects(doc.as_bytes(), &["segments"], 10, 256 * MIB);
    // Dense numbers with no separators: `1-1-1-1...` is one number per byte pair.
    let d = format!("M0 0 l{}", "1-1".repeat(MAX_SVG_BYTES / 3 - 100));
    let doc = format!(r#"<svg viewBox="0 0 1 1"><path d="{d}"/></svg>"#);
    rejects(doc.as_bytes(), &["path"], 10, 256 * MIB);
    // A 7 MiB path of whitespace and one segment is parsed once, however often it is used.
    let blank = format!("M0 0{}", " ".repeat(7 * MIB));
    let uses = r##"<use href="#p"/>"##.repeat(5000);
    let doc = format!(r##"<svg viewBox="0 0 1 1"><defs><path id="p" d="{blank}"/></defs>{uses}</svg>"##);
    assert!(doc.len() < MAX_SVG_BYTES);
    let (r, took, peak) = measure(|| Svg::parse(doc.as_bytes()));
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(peak < 128 * MIB, "{} MiB", peak / MIB);
}

#[test]
fn huge_and_tiny_numbers_nan_and_infinity() {
    let _serial = serial();
    let nums = ["1e39", "-1e39", "1e-39", "1e308", "1e309", "1e-400", "NaN", "nan", "-nan", "inf", "-inf", "Infinity", "1e", "1e+", "0x1p3", "1_000", "١٢٣"];
    let (n, took, peak) = measure(|| {
        let mut n = 0;
        for v in nums {
            let docs = [
                format!(r#"<svg width="{v}" height="{v}"/>"#),
                format!(r#"<svg viewBox="{v} {v} {v} {v}"/>"#),
                svg(&format!(r#"<rect x="{v}" y="{v}" width="{v}" height="{v}"/>"#)),
                svg(&format!(r#"<circle cx="{v}" r="{v}"/><ellipse rx="{v}" ry="{v}"/>"#)),
                svg(&format!(r#"<path d="M{v} {v} L{v} {v} C{v} {v} {v} {v} {v} {v} A{v} {v} {v} 0 0 {v} {v}"/>"#)),
                svg(&format!(r#"<path d="M0 0 A {v} {v} 0 1 1 5 5"/>"#)),
                svg(&format!(r#"<path d="M0 0 L5 5" stroke="red" stroke-width="{v}" stroke-miterlimit="{v}" stroke-dashoffset="{v}" stroke-dasharray="{v} {v}"/>"#)),
                svg(&format!(r#"<g transform="translate({v}) scale({v}) rotate({v}) matrix({v} {v} {v} {v} {v} {v}) skewX({v})"><rect width="1" height="1"/></g>"#)),
                svg(&format!(r#"<text x="{v}" y="{v}" font-size="{v}">a</text>"#)),
                svg(&format!(r#"<rect width="1" height="1" fill-opacity="{v}" opacity="{v}" fill="rgb({v},{v},{v})"/>"#)),
                svg(&format!(r#"<polyline points="{v},{v} {v},{v}"/>"#)),
            ];
            for d in docs {
                // No panic and no hang; whether it is accepted is the parser's business, but when it is
                // accepted it must also render.
                if let Ok(s) = Svg::parse(d.as_bytes()) {
                    let mut doc = Document::new();
                    doc.add_svg(s, 100.0);
                    let _ = doc.render();
                }
                n += 1;
            }
        }
        n
    });
    assert!(n > 100);
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert!(peak < 64 * MIB, "{} MiB", peak / MIB);
    // The specific cases: out-of-range values are errors that name the element.
    rejects(svg(r#"<rect x="1e39" width="3" height="3"/>"#).as_bytes(), &["rect", "out of range"], 5, MIB);
    rejects(svg(r#"<rect width="NaN" height="3"/>"#).as_bytes(), &["rect", "width"], 5, MIB);
    rejects(svg(r#"<rect width="inf" height="3"/>"#).as_bytes(), &["rect", "width"], 5, MIB);
    rejects(svg(r#"<path d="M 0 0 L 1e999 0"/>"#).as_bytes(), &["path"], 5, MIB);
    rejects(svg(r#"<g transform="scale(1e200) scale(1e200)"><rect width="1" height="1"/></g>"#).as_bytes(), &["transform"], 5, MIB);
    assert!(Svg::parse(svg(r#"<rect x="1e-39" width="1e-39" height="3"/>"#).as_bytes()).is_ok());
}

#[test]
fn thirty_three_dashes_and_other_value_limits() {
    let _serial = serial();
    let ok = vec!["1"; 32].join(" ");
    let bad = vec!["1"; 33].join(" ");
    let shape = |d: &str| svg(&format!(r#"<path d="M0 0 L5 5" stroke="red" stroke-dasharray="{d}"/>"#));
    assert!(Svg::parse(shape(&ok).as_bytes()).is_ok());
    rejects(shape(&bad).as_bytes(), &["stroke-dasharray", "more than 32"], 5, MIB);
    // 65 transforms in one list (the limit is 64); a million numbers in `points`.
    let t = "translate(1) ".repeat(65);
    rejects(svg(&format!(r#"<rect width="1" height="1" transform="{t}"/>"#)).as_bytes(), &["transform", "64"], 5, 4 * MIB);
    let p = "1,2 ".repeat(1_100_000);
    rejects(svg(&format!(r#"<polyline points="{p}"/>"#)).as_bytes(), &["points"], 10, 256 * MIB);
}

#[test]
fn a_one_megabyte_attribute_is_handled_in_time() {
    let _serial = serial();
    let big = "x".repeat(MIB);
    for (attr, el) in [("fill", "rect"), ("stroke", "rect"), ("class", "rect"), ("data-x", "rect"), ("id", "rect"), ("transform", "rect"), ("style", "rect"), ("d", "path"), ("points", "polyline"), ("font-family", "text")] {
        let doc = svg(&format!(r#"<{el} {attr}="{big}" width="1" height="1"/>"#));
        let (r, took, peak) = measure(|| Svg::parse(doc.as_bytes()));
        // Some are ignored, some are values that fail; none may take long or hold much.
        let _ = r;
        assert!(took < Duration::from_secs(10), "{attr}: {took:?}");
        assert!(peak < 64 * MIB, "{attr}: {} MiB", peak / MIB);
    }
    // A megabyte of valid white space in values and between attributes.
    let ws = " ".repeat(MIB);
    let doc = svg(&format!(r#"<rect width="1" height="1" fill="red{ws}" transform="{ws}translate(1){ws}" style="{ws}fill:blue{ws};{ws}"/>"#));
    assert!(measure(|| Svg::parse(doc.as_bytes())).0.is_ok());
}

#[test]
fn input_over_the_size_limit_is_rejected_before_anything_is_parsed() {
    let _serial = serial();
    let doc = vec![b' '; MAX_SVG_BYTES + 1];
    rejects(&doc, &["bytes", &MAX_SVG_BYTES.to_string()], 1, MIB);
    // Exactly the limit is looked at (and found to have no root).
    let at_limit = vec![b' '; MAX_SVG_BYTES];
    rejects(&at_limit, &["no root"], 5, 32 * MIB);
}

#[test]
fn entity_expansion_and_external_references_are_not_possible() {
    let _serial = serial();
    let laughs = r#"<?xml version="1.0"?><!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;"><!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">]><svg viewBox="0 0 1 1"><text>&lol3;</text></svg>"#;
    rejects(laughs.as_bytes(), &["DOCTYPE"], 2, MIB);
    let ext = r#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg viewBox="0 0 1 1"><text>&xxe;</text></svg>"#;
    rejects(ext.as_bytes(), &["DOCTYPE"], 2, MIB);
    rejects(svg("<text>&xxe;</text>").as_bytes(), &["entity", "xxe"], 2, MIB);
    for href in ["file:///etc/passwd", "http://127.0.0.1/x.svg#a", "//example.com/a", "../a.svg#b", "data:image/svg+xml;base64,AAAA", "a.svg", "#"] {
        rejects(svg(&format!(r#"<use href="{href}"/>"#)).as_bytes(), &["use", "href"], 2, MIB);
        rejects(svg(&format!(r#"<image href="{href}" width="1" height="1"/>"#)).as_bytes(), &["image"], 2, MIB);
    }
    rejects(svg(r#"<rect width="1" height="1" fill="url(file:///etc/passwd)"/>"#).as_bytes(), &["fill", "paint server"], 2, MIB);
}

#[test]
fn a_clone_shares_the_display_list() {
    let _serial = serial();
    let d = "M0 0".to_string() + &" l1 0 l-1 0".repeat(100_000);
    let s = Svg::parse(svg(&format!(r#"<path d="{d}"/>"#)).as_bytes()).unwrap();
    let (c, _, peak) = measure(|| s.clone());
    assert!(peak < 1024, "cloning allocated {peak} bytes");
    // Each block of a document holds its own handle; the segment data exists once.
    let (doc, _, peak) = measure(|| {
        let mut doc = Document::new();
        for _ in 0..50 {
            doc.add_svg(c.clone(), 100.0);
        }
        doc
    });
    assert!(peak < 64 * 1024, "50 blocks of a 200 000 segment path allocated {peak} bytes");
    drop(doc);
}

#[test]
fn a_maximal_document_renders_within_the_caps() {
    let _serial = serial();
    // 99 999 shapes (the limit is 100 000 elements with the root) with fill, stroke and opacity.
    let rect = r#"<rect width="3" height="4" fill="red" stroke="blue" fill-opacity="0.5"/>"#;
    let src = svg(&rect.repeat(MAX_SVG_ELEMENTS - 1));
    assert!(src.len() < MAX_SVG_BYTES);
    let (r, took, peak) = measure(|| {
        let s = Svg::parse(src.as_bytes())?;
        let mut d = Document::new();
        d.add_svg(s, 400.0);
        d.render()
    });
    let bytes = r.unwrap();
    assert!(bytes.len() > 10_000);
    assert!(took < Duration::from_secs(60), "{took:?}");
    assert!(peak < 512 * MIB, "{} MiB", peak / MIB);
}

/// One path of exactly `n` segments (a move and `n - 1` lines), written as 4 bytes each.
fn path_of(n: usize) -> String {
    format!(r#"<path d="M0 0{}"/>"#, "L0 0".repeat(n - 1))
}

#[test]
fn a_use_fan_out_of_one_huge_text_fails_at_the_text_budget() {
    let _serial = serial();
    // 4 MiB of text used 49 000 times: 200 GB of text if every use cloned and measured it.
    let t = "A".repeat(4 * MIB);
    let uses = r##"<use href="#t"/>"##.repeat(49_000);
    let src = svg(&format!(r##"<defs><text id="t">{t}</text></defs>{uses}"##));
    assert!(src.len() < MAX_SVG_BYTES);
    rejects(src.as_bytes(), &["text", "use expansion", "1048576"], 10, 64 * MIB);
    // Many uses of a short text pass the budget together, though each is far below it: 1 MB of text is
    // accepted, a little more is not. The uses share one string, so the memory stays near the input's.
    let one = |n: usize| {
        let t = "A".repeat(100_000);
        svg(&format!(r##"<defs><text id="t">{t}</text></defs>{}"##, r##"<use href="#t"/>"##.repeat(n)))
    };
    let (r, took, peak) = measure(|| Svg::parse(one(10).as_bytes()));
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(peak < 32 * MIB, "{} MiB", peak / MIB);
    rejects(one(11).as_bytes(), &["text", "use expansion"], 10, 32 * MIB);
    // Text drawn once, by itself, is held to the same total.
    rejects(svg(&format!("<text>{}</text>", "A".repeat(2 * MIB))).as_bytes(), &["text", "use expansion"], 10, 64 * MIB);
}

#[test]
fn every_shape_checks_the_segment_budget_after_a_path_that_spends_it() {
    let _serial = serial();
    let full = path_of(MAX_SVG_SEGMENTS);
    for (tag, shape) in [
        ("rect", r#"<rect width="1" height="1"/>"#),
        ("circle", r#"<circle r="1"/>"#),
        ("ellipse", r#"<ellipse rx="1" ry="1"/>"#),
        ("line", r#"<line x2="1"/>"#),
        ("polyline", r#"<polyline points="0,0 1,1"/>"#),
        ("polygon", r#"<polygon points="0,0 1,1 2,0"/>"#),
    ] {
        rejects(svg(&format!("{full}{shape}")).as_bytes(), &[tag, "segments"], 20, 256 * MIB);
    }
    // Several shapes after the spent budget: the second and later ones see a budget already past zero.
    let rects = r#"<rect width="1" height="1"/><circle r="1"/><line x2="1"/>"#;
    rejects(svg(&format!("{full}{rects}{rects}")).as_bytes(), &["segments"], 20, 256 * MIB);
    // One segment short of a rect does not fit; exactly a rect's five do.
    let rect = r#"<rect width="1" height="1"/>"#;
    rejects(svg(&format!("{}{rect}", path_of(MAX_SVG_SEGMENTS - 4))).as_bytes(), &["rect", "segments"], 20, 256 * MIB);
    let (r, took, peak) = measure(|| Svg::parse(svg(&format!("{}{rect}", path_of(MAX_SVG_SEGMENTS - 5))).as_bytes()));
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert!(peak < 256 * MIB, "{} MiB", peak / MIB);
}

/// The `cm` operands on page 1 of `bytes`.
fn cms(bytes: &[u8]) -> Vec<Vec<f64>> {
    let d = lopdf::Document::load_mem(bytes).expect("lopdf loads the PDF");
    let page = d.get_pages()[&1];
    let ops = Content::decode(&d.get_page_content(page).unwrap()).unwrap().operations;
    let num = |o: &Object| match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => f64::from(*r),
        other => panic!("not a number: {other:?}"),
    };
    ops.iter().filter(|o| o.operator == "cm").map(|o| o.operands.iter().map(num).collect()).collect()
}

#[test]
fn values_that_round_to_zero_are_rejected_and_small_matrices_survive() {
    let _serial = serial();
    // A dash array that is all zeros once written is invalid in PDF; so is a font size that writes as 0.
    let dash = |d: &str| svg(&format!(r#"<path d="M0 0L5 5" stroke="red" stroke-dasharray="{d}"/>"#));
    rejects(dash("0.00001").as_bytes(), &["stroke-dasharray", "written as 0"], 5, MIB);
    rejects(dash("0.00001 0.00004").as_bytes(), &["stroke-dasharray"], 5, MIB);
    assert!(Svg::parse(dash("0.00001 3").as_bytes()).is_ok());
    rejects(svg(r#"<text font-size="0.00001">a</text>"#).as_bytes(), &["font-size", "written as 0"], 5, MIB);
    assert!(Svg::parse(svg(r#"<text font-size="0.0001">a</text>"#).as_bytes()).is_ok());
    // A matrix that only rounding makes singular.
    for t in ["scale(1e-14)", "matrix(1 1 1 1.0000001 0 0)"] {
        rejects(svg(&format!(r#"<rect width="1" height="1" transform="{t}"/>"#)).as_bytes(), &["transform", "singular"], 5, MIB);
    }
    // Small scales are written with their significant digits, not rounded to 4 decimals.
    let src = svg(r#"<g transform="scale(0.00001)"><rect width="30000" height="30000"/></g><g transform="scale(0.00033 0.00066)"><rect width="30000" height="30000"/></g>"#);
    let mut d = Document::new();
    d.add_svg(Svg::parse(src.as_bytes()).unwrap(), 100.0);
    let cm = cms(&d.render().unwrap());
    assert_eq!(cm.len(), 3, "the box and two items: {cm:?}");
    let near = |got: f64, want: f64| (got - want).abs() < want * 1e-5;
    assert!(near(cm[1][0], 1e-5) && near(cm[1][3], 1e-5), "{:?}", cm[1]);
    assert!(near(cm[2][0], 0.00033) && near(cm[2][3], 0.00066), "{:?}", cm[2]);
}

#[test]
fn a_huge_path_is_buffered_in_chunks_not_whole() {
    let _serial = serial();
    // 600 000 cubics, written twice (fill with opacity, then stroke): about 17 MB for one item if buffered whole.
    let d = format!("M0 0{}", "C1 2 3 4 5 6".repeat(600_000));
    let src = format!(r#"<svg viewBox="0 0 10 10"><path d="{d}" fill="red" fill-opacity="0.5" stroke="blue"/></svg>"#);
    assert!(src.len() < MAX_SVG_BYTES);
    let parsed = Svg::parse(src.as_bytes()).unwrap();
    drop(src);
    let mut limits = Limits::default();
    limits.max_content_bytes = MIB;
    let (r, took, peak) = measure(move || {
        let mut doc = Document::new();
        doc.set_limits(limits).unwrap();
        doc.add_svg(parsed, 200.0);
        doc.render()
    });
    assert!(matches!(r, Err(Error::TooLarge(_))), "{:?}", r.map(|b| b.len()));
    assert!(took < Duration::from_secs(20), "{took:?}");
    // The cap, its growth by doubling, and one chunk: nowhere near the whole item.
    assert!(peak < 8 * MIB, "used {} MiB", peak / MIB);
}

#[test]
fn empty_defs_are_not_walked_on_every_use() {
    let _serial = serial();
    // 49 000 empty `defs` in a group, and 49 000 uses of the group: 2.4 billion visits if every use walked them.
    let defs = "<defs/>".repeat(49_000);
    let uses = r##"<use href="#g"/>"##.repeat(49_000);
    let src = svg(&format!(r#"<g id="g">{defs}</g>{uses}"#));
    let (r, took, peak) = measure(|| Svg::parse(src.as_bytes()));
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(peak < 128 * MIB, "{} MiB", peak / MIB);
}

fn stops(n: usize) -> String {
    (0..n).map(|i| format!(r#"<stop offset="{}" stop-color="rgb({},0,0)"/>"#, i as f64 / n as f64, i % 256)).collect()
}

#[test]
fn a_gradient_with_too_many_stops_fails_quickly() {
    let one = |n: usize| svg(&format!(r##"<linearGradient id="g">{}</linearGradient><rect width="5" height="5" fill="url(#g)"/>"##, stops(n)));
    assert!(Svg::parse(one(256).as_bytes()).is_ok());
    rejects(one(257).as_bytes(), &["more than 256 stops"], 5, 64 * MIB);
    // Sixty thousand stops are refused at the 257th, not parsed and kept.
    rejects(one(60_000).as_bytes(), &["more than 256 stops"], 5, 64 * MIB);
}

#[test]
fn more_than_4096_distinct_gradient_patterns_fail_with_too_large() {
    let _serial = serial();
    let uses: String = (0..4200).map(|i| format!(r##"<use href="#r" x="{i}"/>"##)).collect();
    let src = svg(&format!(
        r##"<defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect id="r" width="1" height="1" fill="url(#g)"/></defs>{uses}"##
    ));
    let parsed = Svg::parse(src.as_bytes()).unwrap();
    let (r, took, peak) = measure(move || {
        let mut doc = Document::new();
        doc.add_svg(parsed, 200.0);
        doc.render()
    });
    match r {
        Err(Error::TooLarge(m)) => assert!(m.contains("gradient patterns"), "{m}"),
        other => panic!("{:?}", other.map(|b| b.len())),
    }
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert!(peak < 64 * MIB, "{} MiB", peak / MIB);
    // The same uses at one place share one pattern and render.
    let same: String = r##"<use href="#r"/>"##.repeat(4200);
    let src = svg(&format!(
        r##"<defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect id="r" width="1" height="1" fill="url(#g)"/></defs>{same}"##
    ));
    let mut doc = Document::new();
    doc.add_svg(Svg::parse(src.as_bytes()).unwrap(), 200.0);
    let bytes = doc.render().unwrap();
    assert_eq!(bytes.windows(14).filter(|w| *w == b"/PatternType 2").count(), 1);
}

#[test]
fn large_patterns_count_against_the_content_cap() {
    let _serial = serial();
    // 256 stops make a pattern of about 25 KB; 300 distinct ones are 7 MB, over a cap of 1 MiB.
    let uses: String = (0..300).map(|i| format!(r##"<use href="#r" x="{i}"/>"##)).collect();
    let src = svg(&format!(
        r##"<defs><linearGradient id="g">{}</linearGradient><rect id="r" width="1" height="1" fill="url(#g)"/></defs>{uses}"##,
        stops(256)
    ));
    let parsed = Svg::parse(src.as_bytes()).unwrap();
    let mut limits = Limits::default();
    limits.max_content_bytes = MIB;
    let (r, took, peak) = measure(move || {
        let mut doc = Document::new();
        doc.set_limits(limits).unwrap();
        doc.add_svg(parsed, 200.0);
        doc.render()
    });
    assert!(matches!(r, Err(Error::TooLarge(_))), "{:?}", r.map(|b| b.len()));
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(peak < 16 * MIB, "{} MiB", peak / MIB);
}

#[test]
fn a_gradient_used_by_many_shapes_is_parsed_once_and_shared() {
    let _serial = serial();
    let shapes: String = (0..20_000).map(|i| format!(r#"<rect x="{}" y="{}" width="3" height="3" fill="url(#g)"/>"#, i % 100, i / 100)).collect();
    let src = svg(&format!(r##"<linearGradient id="g">{}</linearGradient>{shapes}"##, stops(256)));
    let (r, took, peak) = measure(|| Svg::parse(src.as_bytes()));
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(took < Duration::from_secs(5), "{took:?}");
    // One gradient, not 20 000 copies of its 256 stops.
    assert!(peak < 64 * MIB, "{} MiB", peak / MIB);
}

/// A shape that counts as an element but draws nothing, so a document can reach the document-wide element cap
/// without holding the memory that such a count normally means.
const HIDDEN: &str = r#"<rect width="1" height="1" display="none"/>"#;

/// An SVG of exactly `n` elements: the root and `n - 1` hidden shapes.
fn hidden_svg(n: usize) -> Svg {
    Svg::parse(svg(&HIDDEN.repeat(n - 1)).as_bytes()).unwrap()
}

#[track_caller]
fn refused(r: Result<(), Error>, want: &[&str]) {
    match r {
        Err(Error::BadSvg(m)) => {
            for w in want {
                assert!(m.contains(w), "`{m}` lacks `{w}`");
            }
        }
        other => panic!("accepted past the cap: {other:?}"),
    }
}

#[test]
fn the_svgs_of_one_document_share_an_element_cap() {
    let _serial = serial();
    let full = hidden_svg(MAX_SVG_ELEMENTS);
    let mut doc = Document::new();
    for i in 0..MAX_DOCUMENT_SVG_ELEMENTS / MAX_SVG_ELEMENTS - 1 {
        doc.try_add_svg(full.clone(), 100.0).unwrap_or_else(|e| panic!("svg {i}: {e}"));
    }
    // One element under the cap, then exactly the cap: both fit.
    doc.try_add_svg(hidden_svg(MAX_SVG_ELEMENTS - 1), 100.0).unwrap();
    doc.try_add_svg(hidden_svg(1), 100.0).unwrap();
    let before = doc.render().unwrap();
    // One element more is refused, however large the SVG is, and the document is as it was.
    let want = ["together", "elements after use expansion", &MAX_DOCUMENT_SVG_ELEMENTS.to_string()];
    refused(doc.try_add_svg(hidden_svg(1), 100.0), &want);
    refused(doc.try_add_svg(full.clone(), 100.0), &want);
    assert_eq!(doc.render().unwrap(), before, "a refused SVG changed the document");
}

#[test]
fn the_svgs_of_one_document_share_a_segment_cap() {
    let _serial = serial();
    // One SVG at the limit of one. Every clone shares its display list, so the memory is held once.
    let full = Svg::parse(svg(&path_of(MAX_SVG_SEGMENTS)).as_bytes()).unwrap();
    let mut doc = Document::new();
    for i in 0..MAX_DOCUMENT_SVG_SEGMENTS / MAX_SVG_SEGMENTS {
        doc.try_add_svg(full.clone(), 100.0).unwrap_or_else(|e| panic!("svg {i}: {e}"));
    }
    refused(doc.try_add_svg(full.clone(), 100.0), &["together", "path segments after use expansion", &MAX_DOCUMENT_SVG_SEGMENTS.to_string()]);
    // The cap is on segments: an SVG with none still fits, and the refused one took nothing.
    doc.try_add_svg(hidden_svg(1), 100.0).unwrap();
}

/// An SVG of `uses` uses of one group that a 500-segment clip clips: `500 * uses` clip segments, each use holding its
/// own copy (a clip is moved into the root coordinates for every element it clips, where the uses of a path share
/// it). The segment limit counts them twice, once held and once for the item that writes them: about `1005 * uses`.
fn clipped(uses: usize) -> Svg {
    let clip = format!(r#"<clipPath id="c">{}</clipPath>"#, path_of(500));
    let group = r##"<defs><g id="a" clip-path="url(#c)"><rect width="1" height="1"/></g></defs>"##;
    Svg::parse(svg(&format!("{clip}{group}{}", r##"<use href="#a"/>"##.repeat(uses))).as_bytes()).unwrap()
}

#[test]
fn the_svgs_of_one_document_share_a_cap_on_clip_segments() {
    let _serial = serial();
    let (r, took, peak) = measure(|| {
        let mut doc = Document::new();
        // 400 000 clip segments each, 804 000 segments in all: inside every limit of one SVG, and five of them are
        // 4 million segments, far inside the 10 000 000 a document may hold, though they hold about 107 MiB of clips.
        // Exactly the cap fits.
        for i in 0..MAX_DOCUMENT_SVG_CLIP_SEGMENTS / 400_000 {
            doc.try_add_svg(clipped(800), 100.0).unwrap_or_else(|e| panic!("svg {i}: {e}"));
        }
        let r = doc.try_add_svg(clipped(1), 100.0);
        // The cap is on clips: an SVG without one still fits.
        doc.try_add_svg(hidden_svg(1), 100.0).unwrap();
        r
    });
    refused(r, &["together", "clip path segments after use expansion", &MAX_DOCUMENT_SVG_CLIP_SEGMENTS.to_string()]);
    assert!(took < Duration::from_secs(60), "{took:?}");
    assert!(peak < 256 * MIB, "held {} MiB", peak / MIB);
}

#[test]
fn a_page_of_use_bombs_is_refused_before_the_document_holds_gigabytes() {
    let _serial = serial();
    // About 900 bytes each and inside every limit of one SVG, but each holds some 7 MiB once parsed: the 60 on this
    // page would hold over 400 MiB, and the 16 MiB a page may be would hold over 100 GB.
    let page: String = (0..60).map(|_| format!("{}\n", bomb(5, 8))).collect();
    assert!(page.len() < 64 * 1024);
    let mut doc = Document::new();
    let (r, took, peak) = measure(|| doc.add_html(&page, &HtmlOptions::default()));
    let m = match r {
        Err(Error::BadHtml(m)) => m,
        other => panic!("accepted a page of use bombs: {other:?}"),
    };
    assert!(m.contains("in <svg>") && m.contains("together hold") && m.contains(&MAX_DOCUMENT_SVG_ELEMENTS.to_string()), "{m}");
    // It stops part way down the page, at the SVG that passes the cap, not after reading all of it.
    let line: usize = m.strip_prefix("line ").and_then(|r| r.split(':').next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{m}"));
    assert!((2..60).contains(&line), "refused at line {line} of 60");
    assert!(took < Duration::from_secs(60), "{took:?}");
    assert!(peak < 256 * MIB, "held {} MiB", peak / MIB);
    assert_eq!(doc.render().unwrap(), Document::new().render().unwrap(), "a refused page changed the document");
}
