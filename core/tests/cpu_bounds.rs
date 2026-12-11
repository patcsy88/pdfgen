#![cfg(not(debug_assertions))]

//! CPU bounds: one hostile input shape per test, timed in release (`cargo test --release`). Compiled only without
//! debug assertions: a debug build is 10 to 30 times slower, and these ceilings assume release. CI runs this file in
//! its own `--release` step.
//!
//! Memory is bounded by `Limits` and the fixed HTML and SVG caps, but CPU time is bounded only indirectly, by
//! bytes. Each test builds one input that is legal under every cap and times what it costs end to end: the
//! `add_*` calls plus `render`. Two kinds of assertion:
//!
//! * a ceiling, several times what a quiet machine measures, so a loaded runner does not fail it but a cost that
//!   grows with something other than the input size does;
//! * for a shape that is linear, a ratio: the same shape at twice the size must not cost more than `RATIO` (3.4)
//!   times as much. A linear shape measures about 2 and a quadratic one 3.1 to 4, so this separates them with room
//!   for noise on a shared runner. Each sample is the faster of two runs (when the first took under 5 s), and times
//!   under `FLOOR` seconds count as `FLOOR`, so a scheduling blip or milliseconds of noise cannot fail it.
//!   A test that has a point at four times the smallest size also compares those two against `RATIO_4X` (8): linear
//!   is about 4 and quadratic about 16, which leaves more room for noise than the step of two.
//!
//! A shape that is slow (over 2 s) or superlinear today carries a `TODO(cpu-bound)` naming the function behind
//! it; its assertion holds the bound measured now and is to be tightened when the function is fixed.
//!
//! The tests hold `serial()`, so they run one at a time whatever `--test-threads` says, and every PDF stays in
//! memory. `-- --nocapture` prints one `CPU ...` line per sample. The `#[ignore]`d tests at the end are the same
//! shapes at the largest size each cap allows; they take up to a few minutes and 0.6 GB, run them with `--ignored`.

use pdfgen_core::{Document, Error, Field, FieldKind, Font, HtmlOptions, Link, Table};
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The committed synthetic TrueType font (1152 bytes, no third-party licence).
const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

/// The least time, in seconds, a ratio compares.
const FLOOR: f64 = 0.25;

/// The most a shape may cost at twice the size. See the module documentation.
const RATIO: f64 = 3.4;

/// The most a shape may cost at four times the size (linear is about 4, quadratic about 16).
const RATIO_4X: f64 = 8.0;

static SERIAL: Mutex<()> = Mutex::new(());

/// The tests time CPU work and some hold hundreds of MB, so one runs at a time.
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let v = f();
    (v, start.elapsed())
}

/// The name of the error variant (`TooLarge`, `RowTooTall`, `BadHtml`, ...).
fn variant(e: &Error) -> String {
    format!("{e:?}").split(['(', ' ', '{']).next().unwrap_or("").to_string()
}

/// One measured run: the time of the `add_*` calls, the time of `render` (zero when it is not reached or not
/// asked for) and how it ended: `Ok` or the error variant.
struct Sample {
    case: &'static str,
    n: usize,
    build: Duration,
    run: Duration,
    verdict: String,
}

impl Sample {
    fn new(case: &'static str, n: usize, build: Duration, run: Duration, verdict: String) -> Sample {
        let s = Sample { case, n, build, run, verdict };
        eprintln!("CPU {:<24} n={:<9} build={:>8.3}s render={:>8.3}s  {}", s.case, s.n, s.build.as_secs_f64(), s.run.as_secs_f64(), s.verdict);
        s
    }

    /// A finished `render`: `Ok` with the PDF size, or the error variant.
    fn rendered(case: &'static str, n: usize, build: Duration, r: Result<Vec<u8>, Error>, run: Duration) -> Sample {
        let verdict = match &r {
            Ok(pdf) => format!("Ok ({} B)", pdf.len()),
            Err(e) => variant(e),
        };
        Sample::new(case, n, build, run, verdict)
    }

    fn total(&self) -> f64 {
        (self.build + self.run).as_secs_f64()
    }

    fn render(&self) -> f64 {
        self.run.as_secs_f64()
    }

    /// Fails unless the whole sample took at most `secs`.
    fn within(&self, secs: f64) -> &Sample {
        assert!(self.total() <= secs, "{} n={}: {:.3}s is over the {secs}s ceiling", self.case, self.n, self.total());
        self
    }

    fn ended(&self, verdict: &str) -> &Sample {
        assert_eq!(self.verdict.split(' ').next(), Some(verdict), "{} n={} ended differently", self.case, self.n);
        self
    }
}

/// Runs `f` again when it was quick and keeps the faster of the two, so a scheduling blip cannot fail a ratio.
fn best(f: impl Fn() -> Sample) -> Sample {
    let first = f();
    if first.total() > 5.0 {
        return first;
    }
    let second = f();
    if second.total() < first.total() {
        second
    } else {
        first
    }
}

/// `big` is the same shape as `small` at twice the size: it must not take more than `factor` times as long.
fn assert_ratio(what: &str, small: f64, big: f64, factor: f64) {
    assert!(
        big <= factor * small.max(FLOOR),
        "{what}: {big:.3}s at twice the size against {small:.3}s is over {factor}x (a quadratic cost shows about 4x)"
    );
}

// ----------------------------------------------------------------------------------------------------------------
// 1. Many tiny blocks
// ----------------------------------------------------------------------------------------------------------------

fn tiny_blocks(n: usize) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        for _ in 0..n {
            d.add_text("x", Font::Helvetica, 10.0);
        }
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("tiny_blocks", n, build, r, run)
}

/// About 460 000 one-line blocks fill the 10 000 pages `Limits::max_pages` allows: 250 000 render, a million or more
/// stop with `TooLarge` after the same work, so `render` costs no more for a bigger input.
#[test]
fn many_tiny_blocks_cost_no_more_once_the_page_limit_stops_them() {
    let _g = serial();
    let fits = best(|| tiny_blocks(250_000));
    fits.ended("Ok").within(5.0);
    let million = best(|| tiny_blocks(1_000_000));
    let two_million = best(|| tiny_blocks(2_000_000));
    for s in [&million, &two_million] {
        s.ended("TooLarge").within(5.0);
    }
    assert_ratio("render of 2M tiny blocks against 1M", million.render(), two_million.render(), RATIO);
}

// ----------------------------------------------------------------------------------------------------------------
// 2. One word with no break opportunity
// ----------------------------------------------------------------------------------------------------------------

fn word_text(n: usize) -> Sample {
    let word = "x".repeat(n);
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        d.add_text(&word, Font::Helvetica, 10.0);
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("word_add_text", n, build, r, run)
}

fn word_custom_font(n: usize) -> Sample {
    let word = "x".repeat(n);
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        let id = d.add_font(FONT.to_vec()).expect("the test font loads");
        d.add_text(&word, id, 10.0);
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("word_custom_font", n, build, r, run)
}

fn word_cell(n: usize) -> Sample {
    let word = "x".repeat(n);
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        d.add_table(Table { column_widths: vec![100.0, 100.0], header: None, rows: vec![vec![word.clone(), "y".into()]], font_size: 10.0 });
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("word_in_table_cell", n, build, r, run)
}

/// Runs `add_html` on `html` and, when it is accepted and `render` is asked for, `render`. A refused page ends
/// with the `add_html` error variant.
fn html_sample(case: &'static str, html: &str, n: usize, render: bool) -> Sample {
    let mut doc = Document::new();
    let (added, build) = timed(|| doc.add_html(html, &HtmlOptions::default()));
    match added {
        Err(e) => {
            let s = Sample::new(case, n, build, Duration::ZERO, variant(&e));
            eprintln!("    {}", e.to_string().chars().take(110).collect::<String>());
            s
        }
        Ok(()) if !render => Sample::new(case, n, build, Duration::ZERO, "Ok".into()),
        Ok(()) => {
            let (r, run) = timed(|| doc.render());
            Sample::rendered(case, n, build, r, run)
        }
    }
}

fn word_html(n: usize) -> Sample {
    html_sample("word_add_html", &format!("<p>{}</p>", "x".repeat(n)), n, true)
}

/// 4 and 8 MiB with no space: the word is broken at the line width, so 40 000 to 80 000 lines.
#[test]
fn a_word_with_no_break_opportunity_through_add_text_is_linear() {
    let _g = serial();
    let (small, big) = (best(|| word_text(4 << 20)), best(|| word_text(8 << 20)));
    for s in [&small, &big] {
        s.ended("Ok").within(5.0);
    }
    assert_ratio("add_text word", small.total(), big.total(), RATIO);
}

/// The same word in an added font, where every character costs a glyph lookup.
#[test]
fn a_word_with_no_break_opportunity_in_an_added_font_is_linear() {
    let _g = serial();
    let (small, big) = (best(|| word_custom_font(4 << 20)), best(|| word_custom_font(8 << 20)));
    for s in [&small, &big] {
        s.ended("Ok").within(8.0);
    }
    assert_ratio("added-font word", small.total(), big.total(), RATIO);
}

/// `<p>` takes the text as it comes: only the 16 MiB input limit bounds the word, so 15 MiB is run as well.
#[test]
fn a_word_with_no_break_opportunity_through_add_html_is_linear() {
    let _g = serial();
    let (small, big) = (best(|| word_html(4 << 20)), best(|| word_html(8 << 20)));
    for s in [&small, &big] {
        s.ended("Ok").within(6.0);
    }
    assert_ratio("add_html word", small.total(), big.total(), RATIO);
    word_html(15 << 20).ended("Ok").within(8.0);
}

/// A cell that cannot fit a page is refused after one page of lines is wrapped, not after the whole word.
#[test]
fn a_word_of_a_megabyte_in_a_table_cell_is_refused_at_once() {
    let _g = serial();
    for n in [1 << 20, 2 << 20] {
        word_cell(n).ended("RowTooTall").within(2.0);
    }
}

/// 4 and 8 MiB of line feeds are one empty line each: the pages stop it, not the input.
#[test]
fn millions_of_line_feeds_stop_at_the_page_limit() {
    let _g = serial();
    for n in [4 << 20, 8 << 20] {
        let text = "\n".repeat(n);
        let (doc, build) = timed(|| {
            let mut d = Document::new();
            d.add_text(&text, Font::Helvetica, 10.0);
            d
        });
        let (r, run) = timed(|| doc.render());
        Sample::rendered("line_feeds", n, build, r, run).ended("TooLarge").within(5.0);
    }
}

// ----------------------------------------------------------------------------------------------------------------
// 3. CSS selector matching
// ----------------------------------------------------------------------------------------------------------------

/// `count` rules, `selectors[i % len]` each, with three declarations.
fn sheet(selectors: &[String], count: usize) -> String {
    let mut css = String::new();
    for i in 0..count {
        let _ = writeln!(css, "{} {{ font-size: 10pt; font-weight: bold; font-family: monospace }}", selectors[i % selectors.len()]);
    }
    css
}

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><html><head><style>{css}</style></head><body>{body}</body></html>")
}

/// The most selectors a page may add: the 1000 of `MAX_SELECTORS` less the 9 of the adapter's own sheets.
const AUTHOR_SELECTORS: usize = 990;

/// `elements` copies of `paragraph` under `css`; only `add_html` is timed.
fn css_sample(case: &'static str, css: &str, paragraph: &str, elements: usize) -> Sample {
    html_sample(case, &page(css, &paragraph.repeat(elements)), elements, false)
}

/// Every element carries three class names and the sheet holds 990 rules on its type and those classes, so each
/// of 200 000 elements matches all 990. Matching is a hash lookup by type, class and id, with no combinators, so
/// the cost per element is the rules it matches (15 ns each) and it is linear in elements.
#[test]
fn a_page_of_elements_that_each_match_every_rule_is_linear_in_elements() {
    let _g = serial();
    let sels: Vec<String> = ["p", ".a", ".b", ".c"].iter().map(|s| s.to_string()).collect();
    let css = sheet(&sels, AUTHOR_SELECTORS);
    let p = "<p class=\"a b c\">x</p>";
    let small = best(|| css_sample("css_a_b_c", &css, p, 100_000));
    let big = best(|| css_sample("css_a_b_c", &css, p, 199_990));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 3.3 s for 4.4 MB of HTML. `Sheet::computed` (core/src/html/css.rs:186) copies every matching
    // rule's priority into `hits`, sorts them and overlays each declaration block, per element and per rule, with
    // no cache of the result for equal (type, classes, id) keys. Tighten to 3 s once equal keys share a result.
    big.within(20.0);
    assert_ratio("css a b c", small.total(), big.total(), RATIO);
}

/// 64 class names on an element (the most `MAX_CLASSES` allows), 990 rules spread over them: each element looks up
/// 64 lists and merges about 15 rules from each.
#[test]
fn a_page_of_elements_with_sixty_four_classes_is_linear_in_elements() {
    let _g = serial();
    let sels: Vec<String> = (0..64).map(|i| format!(".c{i}")).collect();
    let css = sheet(&sels, AUTHOR_SELECTORS);
    let classes: Vec<String> = (0..64).map(|i| format!("c{i}")).collect();
    let p = format!("<p class=\"{}\">x</p>", classes.join(" "));
    let small = best(|| css_sample("css_64_classes", &css, &p, 25_000));
    let big = best(|| css_sample("css_64_classes", &css, &p, 50_000));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 35 us per element. `Sheet::computed` (core/src/html/css.rs:186): the duplicate-class check
    // `classes[..i].contains(c)` is quadratic in the 64 names, and the 64 rule lists are merged by `hits.sort()`.
    big.within(12.0);
    assert_ratio("css 64 classes", small.total(), big.total(), RATIO);
}

/// Descendant and child combinators, attribute selectors, pseudo-classes, the universal selector and compound
/// selectors are refused, so no selector can make an element walk its ancestors or attributes; and a sheet over
/// 1000 selectors is refused before it is matched.
#[test]
fn selectors_that_would_need_a_walk_are_refused_and_the_selector_count_is_capped() {
    let _g = serial();
    for css in ["p span { color: red }", "p > span { color: red }", "p + p { color: red }", "a[href] { color: red }", "p:first-child { color: red }", "* { color: red }", "p.a { color: red }"] {
        let mut doc = Document::new();
        let (r, t) = timed(|| doc.add_html(&page(css, "<p>x</p>"), &HtmlOptions::default()));
        assert!(matches!(r, Err(Error::BadHtml(_))), "{css:?} is accepted");
        assert!(t.as_secs_f64() < 1.0, "{css:?} took {t:?} to refuse");
    }
    let sels = vec!["p".to_string()];
    let mut doc = Document::new();
    let (r, t) = timed(|| doc.add_html(&page(&sheet(&sels, 2000), "<p>x</p>"), &HtmlOptions::default()));
    assert!(matches!(r, Err(Error::BadHtml(_))), "2000 selectors are accepted");
    assert!(t.as_secs_f64() < 1.0, "2000 selectors took {t:?} to refuse");
}

// ----------------------------------------------------------------------------------------------------------------
// 4. Nesting, inline SVG, rules, many calls
// ----------------------------------------------------------------------------------------------------------------

/// `chains` paragraphs, each inside 63 nested `div`s: depth 64, the cap, and 64 elements per chain.
fn nested_divs(chains: usize) -> Sample {
    let chain = format!("{}<p>x</p>{}", "<div>".repeat(63), "</div>".repeat(63));
    html_sample("nested_divs_64", &chain.repeat(chains), chains, true)
}

#[test]
fn nesting_to_the_depth_cap_with_many_siblings_is_linear() {
    let _g = serial();
    // 3000 chains of 64 elements are 192 000, close to the 200 000 element cap.
    let (small, big) = (best(|| nested_divs(1_500)), best(|| nested_divs(3_000)));
    for s in [&small, &big] {
        s.ended("Ok").within(3.0);
    }
    assert_ratio("nested divs", small.total(), big.total(), RATIO);
}

/// `n` copies of a 10-element SVG (`MAX_DOCUMENT_SVG_ELEMENTS` is 1 000 000, so 100 000 fit).
fn inline_svgs(n: usize, render: bool) -> Sample {
    let svg = format!("<svg width=\"10\" height=\"10\">{}</svg>", "<g/>".repeat(9));
    html_sample("inline_svg_10_elems", &svg.repeat(n), n, render)
}

#[test]
fn inline_svgs_up_to_the_document_totals_are_linear() {
    let _g = serial();
    let (small, big) = (best(|| inline_svgs(50_000, true)), best(|| inline_svgs(100_000, true)));
    for s in [&small, &big] {
        s.ended("Ok").within(8.0);
    }
    assert_ratio("inline svgs", small.total(), big.total(), RATIO);
}

/// One more SVG than the totals allow is refused after the ones before it are parsed, once.
#[test]
fn inline_svgs_over_the_document_totals_are_refused_after_one_pass() {
    let _g = serial();
    let s = inline_svgs(120_000, false);
    s.ended("BadHtml").within(8.0);
}

#[test]
fn rules_are_linear_up_to_the_element_cap_and_refused_past_it() {
    let _g = serial();
    // 200 000 are accepted; each is an SVG block of two elements, 400 000 of the 1 000 000 allowed.
    let (small, big) = (best(|| html_sample("hr", &"<hr>".repeat(100_000), 100_000, true)), best(|| html_sample("hr", &"<hr>".repeat(199_990), 199_990, true)));
    for s in [&small, &big] {
        s.ended("Ok").within(10.0);
    }
    assert_ratio("hr", small.total(), big.total(), RATIO);
    // A million are refused by the tokenizer at the 200 001st element (`MAX_ELEMENTS`), so the SVG totals are never
    // reached: the cost is one pass over 4 MB.
    html_sample("hr", &"<hr>".repeat(1_000_000), 1_000_000, true).ended("BadHtml").within(2.0);
}

fn add_html_calls(n: usize, bookmark_between: bool) -> Sample {
    let mut doc = Document::new();
    let (_, build) = timed(|| {
        for _ in 0..n {
            doc.add_html("<p>x</p>", &HtmlOptions::default()).expect("a paragraph is valid");
            if bookmark_between {
                doc.add_bookmark("b", 1);
            }
        }
    });
    Sample::new(if bookmark_between { "add_html_calls_bookmarks" } else { "add_html_calls" }, n, build, Duration::ZERO, "Ok".into())
}

/// A server that adds a fragment per call. Every call used to start by looking for the last bookmark of the document
/// (to raise a skipped heading level), and with none it read every block already added: the cost of call k was k, so n
/// calls cost n squared. The lookup now happens at the first heading that gets a bookmark.
#[test]
fn many_small_add_html_calls_on_one_document_are_linear() {
    let _g = serial();
    let (a, b, c) = (best(|| add_html_calls(20_000, false)), best(|| add_html_calls(40_000, false)), best(|| add_html_calls(80_000, false)));
    c.within(5.0);
    assert_ratio("add_html calls, 20 000 to 40 000", a.total(), b.total(), RATIO);
    assert_ratio("add_html calls, 40 000 to 80 000", b.total(), c.total(), RATIO);
    assert_ratio("add_html calls, 20 000 to 80 000", a.total(), c.total(), RATIO_4X);
}

/// The same calls with a bookmark added by hand after each, so the document always ends in a bookmark: also linear.
#[test]
fn many_small_add_html_calls_are_linear_when_a_bookmark_ends_the_scan() {
    let _g = serial();
    let (a, b, c) = (best(|| add_html_calls(20_000, true)), best(|| add_html_calls(40_000, true)), best(|| add_html_calls(80_000, true)));
    c.within(5.0);
    assert_ratio("add_html calls with bookmarks, 20 000 to 40 000", a.total(), b.total(), RATIO);
    assert_ratio("add_html calls with bookmarks, 40 000 to 80 000", b.total(), c.total(), RATIO);
}

// ----------------------------------------------------------------------------------------------------------------
// 5. Links and anchors
// ----------------------------------------------------------------------------------------------------------------

/// `n` anchors, each followed by a text block that is a link (to an earlier or later anchor, or to a URI).
fn links(n: usize) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        for i in 0..n {
            d.add_anchor(&format!("a{i}"));
            d.add_text("x", Font::Helvetica, 10.0);
            let link = if i % 2 == 0 { Link::Anchor(format!("a{}", (i * 7919) % n)) } else { Link::Uri(format!("https://example.com/{i}")) };
            d.link_last(link).expect("a text block takes a link");
        }
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("links_anchors", n, build, r, run)
}

#[test]
fn two_hundred_thousand_links_and_anchors_are_linear() {
    let _g = serial();
    let (small, big) = (best(|| links(200_000)), best(|| links(400_000)));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 6.5 us per link (1.3 us of it the text block) and 250 bytes of PDF per link, so 2.6 s for
    // 400 000 links (8600 pages). Suspected: the link annotation object `Layout::finish` writes per link (a dozen
    // `format!` calls with `{:.2}` floats each) and `Layout::quad`. Linear, so only the ceiling is loose.
    big.within(15.0);
    assert_ratio("links and anchors", small.total(), big.total(), RATIO);
}

// ----------------------------------------------------------------------------------------------------------------
// 6. A 256-column table
// ----------------------------------------------------------------------------------------------------------------

/// 256 columns of 20 pt (the table may be wider than the page) and `rows` rows of 256 one-character cells.
fn wide_table(rows: usize) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        d.add_table(Table { column_widths: vec![20.0; 256], header: None, rows: vec![vec!["x".to_string(); 256]; rows], font_size: 10.0 });
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("table_256_cols", rows, build, r, run)
}

#[test]
fn a_256_column_table_is_linear_in_cells() {
    let _g = serial();
    let (a, b, c) = (best(|| wide_table(2_000)), best(|| wide_table(4_000)), best(|| wide_table(8_000)));
    for s in [&a, &b, &c] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 2.4 us per cell: 1.2 s for 2000 rows, 4.8 to 6.3 s for 8000, 7.9 s for the 13 000 rows the
    // content cap lets through. Suspected: `Layout::layout_row` / `layout_cells` allocate a line vector and a string
    // per cell, then `Layout::draw_row` and `Layout::put_text` format and append two operators per cell.
    c.within(35.0);
    assert_ratio("256 columns, 2000 to 4000 rows", a.total(), b.total(), RATIO);
    assert_ratio("256 columns, 4000 to 8000 rows", b.total(), c.total(), RATIO);
    assert_ratio("256 columns, 2000 to 8000 rows", a.total(), c.total(), RATIO_4X);
}

fn empty_rows(rows: usize) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        d.add_table(Table { column_widths: vec![20.0; 256], header: None, rows: vec![Vec::new(); rows], font_size: 10.0 });
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("table_empty_rows", rows, build, r, run)
}

/// A row with no cells is padded to all 256 columns, so 24 bytes of input make 256 bordered cells.
#[test]
fn rows_with_no_cells_cost_a_full_row_each() {
    let _g = serial();
    let (small, big) = (best(|| empty_rows(2_000)), best(|| empty_rows(4_000)));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 0.6 ms per row of 24 bytes: 12 000 rows (288 KB of input) take 7.2 s, 24 000 reach the
    // content cap after 5.3 s. Input amplification of 256 cells per row: `layout_cells` pads every row to the column
    // count and `Layout::draw_row` draws each empty cell, so a row costs what a full one does.
    big.within(25.0);
    assert_ratio("empty rows", small.total(), big.total(), RATIO);
}

/// The same through HTML: 60 columns (the most a 495 pt text width gives more than 8 pt each) and `rows` empty
/// `<tr></tr>` of 9 bytes.
fn html_empty_rows(rows: usize) -> Sample {
    let html = format!("<table><tr>{}</tr>{}</table>", "<td></td>".repeat(60), "<tr></tr>".repeat(rows));
    html_sample("html_empty_rows_60", &html, rows, true)
}

#[test]
fn empty_html_table_rows_cost_a_full_row_each() {
    let _g = serial();
    let (small, big) = (best(|| html_empty_rows(8_000)), best(|| html_empty_rows(16_000)));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 150 us per 9-byte row: 40 000 rows (360 KB) take 6.0 s, 80 000 reach the content cap after
    // 4.8 s. Same cause as `rows_with_no_cells_cost_a_full_row_each` (`layout_cells`, `Layout::draw_row`).
    big.within(20.0);
    assert_ratio("empty html rows", small.total(), big.total(), RATIO);
}

// ----------------------------------------------------------------------------------------------------------------
// 7. Bookmarks
// ----------------------------------------------------------------------------------------------------------------

/// `n` bookmarks with `title`, levels 1 to 8 and back (each at most one deeper than the one before).
fn bookmarks(n: usize, title: &str) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        for i in 0..n {
            let k = i % 15;
            let level = if k < 8 { k + 1 } else { 15 - k };
            d.add_bookmark(title, level as u8);
        }
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered("bookmarks", n, build, r, run)
}

#[test]
fn a_hundred_thousand_bookmarks_are_linear() {
    let _g = serial();
    let (small, big) = (best(|| bookmarks(100_000, "Section title")), best(|| bookmarks(200_000, "Section title")));
    for s in [&small, &big] {
        s.ended("Ok").within(5.0);
    }
    assert_ratio("bookmarks", small.total(), big.total(), RATIO);
}

/// 1 KB titles of non-ASCII characters, which a PDF writes as UTF-16BE hex.
#[test]
fn bookmarks_with_long_non_ascii_titles_are_linear() {
    let _g = serial();
    let title = "\u{e9}".repeat(512);
    let (small, big) = (best(|| bookmarks(20_000, &title)), best(|| bookmarks(40_000, &title)));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 75 us per title, 3.0 s for 40 000 and 8.0 s for the 110 000 the content cap lets through
    // (6 times a 1 KB ASCII title, measured). `pdf_text_string` allocates a `format!("{u:04X}")` per UTF-16 unit,
    // and `Layout::mark` and `Layout::finish` each call it once per title.
    big.within(20.0);
    assert_ratio("long bookmark titles", small.total(), big.total(), RATIO);
}

// ----------------------------------------------------------------------------------------------------------------
// 8. Form fields
// ----------------------------------------------------------------------------------------------------------------

/// `n` fields of height 8 (the least), named `f0`, `f1`, ...: text fields (one appearance stream each) or check
/// boxes (two). There is no limit on fields: 46 fit a page, so 460 000 fill `max_pages`.
fn fields(n: usize, checkbox: bool) -> Sample {
    let (doc, build) = timed(|| {
        let mut d = Document::new();
        for i in 0..n {
            let (kind, w) = if checkbox { (FieldKind::Checkbox { checked: false }, 8.0) } else { (FieldKind::Text { value: String::new(), multiline: false }, 100.0) };
            d.add_field(Field { name: format!("f{i}"), kind, width: w, height: 8.0, tooltip: None, required: false, read_only: false });
        }
        d
    });
    let (r, run) = timed(|| doc.render());
    Sample::rendered(if checkbox { "fields_checkbox" } else { "fields_text" }, n, build, r, run)
}

#[test]
fn text_fields_cost_a_stream_each() {
    let _g = serial();
    let (small, big) = (best(|| fields(40_000, false)), best(|| fields(80_000, false)));
    for s in [&small, &big] {
        s.ended("Ok");
    }
    // TODO(cpu-bound): 16 us per field, of which 11 us is `deflate` (measured: 160 000 small streams take 1.8 s),
    // called once per appearance stream by `write_extras` (core/src/forms.rs) with a new miniz compressor, whose
    // ~300 KB of tables are allocated and cleared per call; 460 000 fields take 7.1 s.
    big.within(15.0);
    assert_ratio("text fields", small.total(), big.total(), RATIO);
}

/// A check box has two streams. The time per stream depends on the allocator: with the default `mmap` threshold of
/// glibc each 300 KB compressor state is mapped and unmapped (30 page faults, 3 s of system time for 80 000
/// streams) and a field costs up to 140 us; once something large was freed it is 30 to 50 us. So the ceiling is
/// per field, 700 us, and there is no ratio.
#[test]
fn check_boxes_cost_two_streams_each() {
    let _g = serial();
    for n in [20_000, 40_000] {
        let s = fields(n, true);
        s.ended("Ok");
        // TODO(cpu-bound): `deflate` per stream as above; 300 000 check boxes (about the most that pass the content
        // cap: 380 000 do not) take 9 s after other tests have run in the process and 41 s alone in a fresh one.
        s.within(n as f64 * 700e-6);
    }
}

// ----------------------------------------------------------------------------------------------------------------
// The shapes at the largest size each cap allows (`cargo test --release --test cpu_bounds -- --ignored`)
// ----------------------------------------------------------------------------------------------------------------

/// 256 columns: 13 000 rows (3.3 million cells) pass the 256 MiB content cap, 14 000 do not.
#[test]
#[ignore = "8 s and 14 s, 0.5 GB"]
fn at_the_cap_a_256_column_table() {
    let _g = serial();
    wide_table(13_000).ended("Ok").within(60.0);
    wide_table(14_000).ended("TooLarge").within(60.0);
}

#[test]
#[ignore = "8 s and 6 s, 0.3 GB"]
fn at_the_cap_rows_with_no_cells() {
    let _g = serial();
    empty_rows(12_000).ended("Ok").within(60.0);
    empty_rows(24_000).ended("TooLarge").within(60.0);
}

/// 110 000 titles of 1 KB take 241 MB of PDF; the short-title cap is far higher (1.2 million pass).
#[test]
#[ignore = "8 s and 2 s, 0.6 GB"]
fn at_the_cap_bookmarks() {
    let _g = serial();
    bookmarks(110_000, &"\u{e9}".repeat(512)).ended("Ok").within(60.0);
    bookmarks(1_200_000, "Section title").ended("Ok").within(30.0);
}

/// Text fields stop at the page limit (460 000), check boxes earlier at the content cap (300 000 pass, 380 000
/// do not).
#[test]
#[ignore = "7 s, 9 s (41 s alone in a fresh process) and 1 s, 0.5 GB"]
fn at_the_cap_form_fields() {
    let _g = serial();
    fields(460_000, false).ended("Ok").within(60.0);
    fields(300_000, true).ended("Ok").within(300.0);
    fields(380_000, true).ended("TooLarge").within(60.0);
}

/// 200 000 check boxes in 7.8 MB of HTML, the element cap.
#[test]
#[ignore = "7 s (up to 30 s with the glibc page-fault effect), 0.3 GB"]
fn at_the_cap_html_check_boxes() {
    let _g = serial();
    let mut html = String::new();
    for i in 0..199_990 {
        let _ = write!(html, "<input type=\"checkbox\" name=\"n{i}\">");
    }
    html_sample("html_checkboxes", &html, 199_990, true).ended("Ok").within(150.0);
}

/// 1000 calls on a document that holds 400 000 blocks and no bookmark: 2.8 ms each.
#[test]
#[ignore = "3 s, 0.4 GB"]
fn at_the_cap_add_html_on_a_large_document() {
    let _g = serial();
    let mut doc = Document::new();
    for _ in 0..400_000 {
        doc.add_text("x", Font::Helvetica, 10.0);
    }
    let (_, build) = timed(|| {
        for _ in 0..1_000 {
            doc.add_html("<p>x</p>", &HtmlOptions::default()).expect("a paragraph is valid");
        }
    });
    Sample::new("add_html_on_400k_doc", 1_000, build, Duration::ZERO, "Ok".into()).within(30.0);
}
