//! Documents built and rendered on many threads at once: each result must equal the one a lone thread produces,
//! and a failure on one thread must not leak into another. This is the proof behind the README Threading section
//! (the library shares no mutable state; the process-wide font counter and font metrics must not couple documents).

use pdfgen_core::{Document, Error, Font, Table};
use std::sync::{Barrier, Arc};

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");
const WORKERS: usize = 8;
const DOCS: usize = 20;

/// A document that depends on `(w, i)`: built-in text, an added font used for text and a table, and a page break.
fn build(w: usize, i: usize) -> Result<Vec<u8>, Error> {
    let mut d = Document::new();
    let font = d.add_font(FONT.to_vec())?;
    d.add_text(&format!("worker {w} document {i}"), Font::Helvetica, 12.0);
    d.add_text(&format!("custom {w}-{i} {}", "word ".repeat(10 + (w * 7 + i) % 40)), font, 11.0);
    d.add_table_with_font(
        Table {
            column_widths: vec![90.0, 90.0],
            header: Some(vec![format!("w{w}"), format!("i{i}")]),
            rows: (0..3 + (w + i) % 5).map(|r| vec![format!("r{r}"), format!("{}", w * 1000 + i)]).collect(),
            font_size: 10.0,
        },
        font,
    );
    d.add_page_break();
    d.add_text(&format!("end {w}/{i}"), Font::Courier, 9.0);
    d.render()
}

/// A render that fails the same way every time: a table row far taller than any page.
fn failing(w: usize) -> Result<Vec<u8>, Error> {
    let mut d = Document::new();
    d.add_text(&format!("about to fail on {w}"), Font::Helvetica, 12.0);
    d.add_table(Table {
        column_widths: vec![9.0],
        header: None,
        rows: vec![vec!["word ".repeat(20_000)]],
        font_size: 12.0,
    });
    d.render()
}

#[test]
fn concurrent_documents_match_sequential_rendering_and_keep_their_own_errors() {
    let reference: Vec<Vec<Vec<u8>>> =
        (0..WORKERS).map(|w| (0..DOCS).map(|i| build(w, i).expect("sequential build")).collect()).collect();
    let expected_error = failing(0).expect_err("the reference failure must fail").to_string();
    // Documents differ from one another, so a result mixed up between threads cannot match by accident.
    assert_ne!(reference[0][0], reference[1][0]);
    assert_ne!(reference[0][0], reference[0][1]);

    let start = Arc::new(Barrier::new(WORKERS));
    let handles: Vec<_> = (0..WORKERS)
        .map(|w| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                let mut out = Vec::with_capacity(DOCS);
                let mut errors = Vec::new();
                for i in 0..DOCS {
                    out.push(build(w, i).expect("concurrent build"));
                    if i % 5 == 0 {
                        errors.push(failing(w).expect_err("the failing document must fail").to_string());
                    }
                }
                (out, errors)
            })
        })
        .collect();

    for (w, h) in handles.into_iter().enumerate() {
        let (out, errors) = h.join().expect("a worker panicked");
        for (i, pdf) in out.iter().enumerate() {
            assert!(*pdf == reference[w][i], "worker {w} document {i}: {} bytes differ from the sequential {}", pdf.len(), reference[w][i].len());
        }
        assert_eq!(errors.len(), DOCS / 5);
        assert!(errors.iter().all(|e| *e == expected_error), "worker {w} saw another thread's error: {errors:?}");
    }
}
