//! Page size and margins (`PageSetup`, `Document::set_page`): validation, the media box, where text, images,
//! tables, notes, headers and footers land, wrapping to the text width, pagination and the HTML adapter.

use lopdf::content::Content;
use lopdf::Object;
use pdfgen_core::{AnnotKind, Document, Error, Field, FieldKind, Font, HeaderFooter, HtmlOptions, Image, PageSetup, Table};

mod common;

fn setup(f: impl FnOnce(&mut PageSetup)) -> PageSetup {
    let mut p = PageSetup::default();
    f(&mut p);
    p
}

fn doc(p: PageSetup) -> Document {
    let mut d = Document::new();
    d.set_page(p).unwrap();
    d
}

fn num(o: &Object) -> f32 {
    common::num(o)
}

/// The `/MediaBox` of each page.
fn media_boxes(bytes: &[u8]) -> Vec<Vec<f32>> {
    let d = common::load(bytes);
    d.get_pages()
        .values()
        .map(|&id| {
            let page = d.get_object(id).unwrap().as_dict().unwrap();
            common::nums(&d, page.get(b"MediaBox").unwrap())
        })
        .collect()
}

/// Every operation of each page.
fn operations(bytes: &[u8]) -> Vec<Vec<lopdf::content::Operation>> {
    let d = common::load(bytes);
    d.get_pages().values().map(|&id| Content::decode(&d.get_page_content(id).unwrap()).unwrap().operations).collect()
}

/// Every `Td` + `Tj` pair of each page: (x, y, shown text).
fn shown(bytes: &[u8]) -> Vec<Vec<(f32, f32, String)>> {
    operations(bytes)
        .into_iter()
        .map(|ops| {
            let (mut x, mut y) = (0.0, 0.0);
            let mut out = Vec::new();
            for op in &ops {
                match op.operator.as_str() {
                    "Td" => (x, y) = (num(&op.operands[0]), num(&op.operands[1])),
                    "Tj" => {
                        let Object::String(s, _) = &op.operands[0] else { panic!("Tj operand") };
                        out.push((x, y, String::from_utf8_lossy(s).into_owned()));
                    }
                    _ => {}
                }
            }
            out
        })
        .collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

#[test]
fn the_default_page_is_a4_with_50_pt_margins_and_changes_nothing() {
    let build = |set: bool| {
        let mut d = Document::new();
        if set {
            d.set_page(PageSetup::default()).unwrap();
        }
        d.add_text("hello", Font::Helvetica, 12.0);
        d.add_table(Table { column_widths: vec![100.0], header: Some(vec!["h".into()]), rows: vec![vec!["a".into()]], font_size: 10.0 });
        d.render().unwrap()
    };
    let (plain, set) = (build(false), build(true));
    assert_eq!(plain, set);
    assert_eq!(media_boxes(&plain), vec![vec![0.0, 0.0, 595.0, 842.0]]);
    let p = PageSetup::default();
    assert_eq!((p.width, p.height, p.margin_top, p.margin_right, p.margin_bottom, p.margin_left), (595.0, 842.0, 50.0, 50.0, 50.0, 50.0));
    assert_eq!(Document::new().page(), p);
}

#[test]
fn the_media_box_and_the_first_line_follow_the_setup() {
    let mut d = doc(setup(|p| {
        p.width = 612.0;
        p.height = 792.0;
        p.margin_top = 36.0;
        p.margin_left = 72.0;
    }));
    d.add_text("a", Font::Helvetica, 10.0);
    d.add_page_break();
    d.add_text("b", Font::Helvetica, 10.0);
    let bytes = d.render().unwrap();
    assert_eq!(media_boxes(&bytes), vec![vec![0.0, 0.0, 612.0, 792.0]; 2]);
    // The line box is 12 tall, its top is at 792 - 36, and the baseline is 0.2 em above its bottom.
    for page in shown(&bytes) {
        let (x, y, _) = &page[0];
        assert!(near(*x, 72.0) && near(*y, 792.0 - 36.0 - 12.0 + 2.0), "first line at ({x}, {y})");
    }
    common::assert_conformant("page_letter", &bytes);
}

#[test]
fn text_wraps_to_the_text_width() {
    // Courier is 600/1000 em: at 10 pt a character is 6 pt, and a 252 pt text area holds 42 of them.
    let mut d = doc(setup(|p| {
        p.width = 272.0;
        p.height = 400.0;
        p.margin_left = 10.0;
        p.margin_right = 10.0;
    }));
    d.add_text(&"abcdefghi ".repeat(10), Font::Courier, 10.0);
    let lines: Vec<(f32, String)> = shown(&d.render().unwrap()).concat().into_iter().map(|(x, _, s)| (x, s)).collect();
    let lens: Vec<usize> = lines.iter().map(|(_, s)| s.len()).collect();
    // Four words (39 characters) fit; five (49) do not.
    assert_eq!(lens, vec![39, 39, 19]);
    assert!(lines.iter().all(|(x, _)| near(*x, 10.0)));
}

#[test]
fn every_line_stays_inside_the_top_and_bottom_margins() {
    let mut d = doc(setup(|p| {
        p.height = 200.0;
        p.margin_top = 20.0;
        p.margin_bottom = 100.0;
    }));
    for i in 0..30 {
        d.add_text(&format!("line {i}"), Font::Courier, 10.0);
    }
    let pages = shown(&d.render().unwrap());
    // 80 pt of text area and 16 pt per block (12 for the line, 4 for the gap): five blocks a page.
    assert_eq!(pages.len(), 6);
    for (n, page) in pages.iter().enumerate() {
        assert_eq!(page.len(), 5, "page {}", n + 1);
        for (_, y, s) in page {
            assert!(*y >= 100.0 && *y <= 200.0 - 20.0, "{s:?} on page {} is at y {y}", n + 1);
        }
        assert!(near(page[0].1, 200.0 - 20.0 - 12.0 + 2.0), "page {} starts at y {}", n + 1, page[0].1);
    }
}

#[test]
fn an_image_is_scaled_to_the_text_area() {
    let mut d = doc(setup(|p| {
        p.width = 400.0;
        p.height = 500.0;
        p.margin_top = 20.0;
        p.margin_right = 20.0;
        p.margin_bottom = 20.0;
        p.margin_left = 20.0;
    }));
    d.add_image(Image::gray(1, 1, vec![0]).unwrap(), 10_000.0);
    let ops = &operations(&d.render().unwrap())[0];
    let cm = ops.iter().find(|o| o.operator == "cm").expect("an image matrix");
    let v: Vec<f32> = cm.operands.iter().map(num).collect();
    // 360 pt wide (the text width), square, with its top at the top margin.
    assert!(near(v[0], 360.0) && near(v[3], 360.0), "{v:?}");
    assert!(near(v[4], 20.0) && near(v[5], 500.0 - 20.0 - 360.0), "{v:?}");

    // A tall image is limited by the text height instead.
    let mut d = doc(setup(|p| {
        p.width = 400.0;
        p.height = 200.0;
        p.margin_top = 20.0;
        p.margin_bottom = 20.0;
    }));
    d.add_image(Image::gray(1, 1, vec![0]).unwrap(), 10_000.0);
    let ops = &operations(&d.render().unwrap())[0];
    let v: Vec<f32> = ops.iter().find(|o| o.operator == "cm").unwrap().operands.iter().map(num).collect();
    assert!(near(v[0], 160.0) && near(v[3], 160.0), "{v:?}");
}

#[test]
fn a_row_too_tall_for_the_text_height_is_rejected_and_fits_a_taller_page() {
    let t = || Table { column_widths: vec![100.0], header: None, rows: vec![vec!["word ".repeat(100)]], font_size: 10.0 };
    let mut d = Document::new();
    d.add_table(t());
    d.render().unwrap();

    let mut d = doc(setup(|p| {
        p.height = 200.0;
        p.margin_top = 50.0;
        p.margin_bottom = 50.0;
    }));
    d.add_table(t());
    assert_eq!(d.render(), Err(Error::RowTooTall));
}

#[test]
fn the_text_size_ceiling_follows_the_text_height() {
    let build = |size: f32| {
        let mut d = doc(setup(|p| {
            p.height = 100.0;
            p.margin_top = 20.0;
            p.margin_bottom = 20.0;
        }));
        d.add_text("a", Font::Helvetica, size);
        d.render()
    };
    // The text area is 60 pt tall: a line (size * 1.2) may be at most that.
    build(49.0).unwrap();
    assert!(matches!(build(51.0), Err(Error::BadDimension(_))));
    // The same size is fine on an A4 page.
    let mut d = Document::new();
    d.add_text("a", Font::Helvetica, 51.0);
    d.render().unwrap();
}

#[test]
fn set_page_rejects_what_cannot_be_laid_out_and_keeps_the_old_page() {
    let mut d = Document::new();
    let keep = setup(|p| p.margin_left = 20.0);
    d.set_page(keep).unwrap();
    let bad = [
        setup(|p| p.width = 71.9),
        setup(|p| p.height = 14_400.5),
        setup(|p| p.width = f32::NAN),
        setup(|p| p.height = f32::INFINITY),
        setup(|p| p.margin_top = -1.0),
        setup(|p| p.margin_right = f32::NAN),
        setup(|p| p.margin_bottom = f32::INFINITY),
        // Margins that leave a text area under 36 pt, in each direction.
        setup(|p| {
            p.margin_left = 300.0;
            p.margin_right = 300.0;
        }),
        setup(|p| p.margin_top = 800.0),
        setup(|p| {
            p.width = 100.0;
            p.margin_left = 33.0;
            p.margin_right = 32.0;
        }),
    ];
    for p in bad {
        assert!(matches!(d.set_page(p), Err(Error::BadDimension(_))), "{p:?}");
        assert_eq!(d.page(), keep, "{p:?} changed the page");
    }
    // The limits themselves are accepted: the smallest and the largest page, and a text area of exactly 36 pt.
    for p in [
        setup(|p| {
            p.width = 72.0;
            p.height = 72.0;
            p.margin_top = 0.0;
            p.margin_right = 0.0;
            p.margin_bottom = 18.0;
            p.margin_left = 0.0;
        }),
        setup(|p| {
            p.width = 14_400.0;
            p.height = 14_400.0;
        }),
        setup(|p| {
            p.width = 172.0;
            p.margin_left = 68.0;
            p.margin_right = 68.0;
        }),
    ] {
        d.set_page(p).unwrap();
        assert_eq!(d.page(), p);
    }
}

#[test]
fn the_smallest_page_renders() {
    let mut d = doc(setup(|p| {
        p.width = 72.0;
        p.height = 72.0;
        p.margin_top = 0.0;
        p.margin_right = 0.0;
        p.margin_bottom = 0.0;
        p.margin_left = 0.0;
    }));
    d.add_text("one two three four five six seven", Font::Helvetica, 10.0);
    let bytes = d.render().unwrap();
    assert_eq!(media_boxes(&bytes)[0], vec![0.0, 0.0, 72.0, 72.0]);
    assert!(shown(&bytes).iter().flatten().all(|(x, y, _)| *x >= 0.0 && *y >= 0.0 && *y <= 72.0));
}

#[test]
fn headers_and_footers_follow_the_page_and_the_margins() {
    let mut d = doc(setup(|p| {
        p.width = 400.0;
        p.height = 300.0;
        p.margin_left = 30.0;
        p.margin_right = 70.0;
    }));
    d.add_text("body", Font::Helvetica, 12.0);
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("1".into());
    hf.header.center = Some("1".into());
    hf.footer.right = Some("1".into());
    d.set_header_footer(hf).unwrap();
    let bytes = d.render().unwrap();
    let page = &shown(&bytes)[0];
    let at = |y: f32| -> Vec<f32> { page.iter().filter(|(_, py, _)| near(*py, y)).map(|(x, _, _)| *x).collect() };
    // "1" is 556/1000 em: 5.004 pt at 9 pt.
    let w = 5.004;
    let header = at(300.0 - 30.0);
    assert_eq!(header.len(), 2, "{page:?}");
    assert!(near(header[0], 30.0));
    // Centred in the text area (30 to 330), not on the page.
    assert!(near(header[1], 180.0 - w / 2.0), "{header:?}");
    let footer = at(30.0);
    assert_eq!(footer.len(), 1);
    assert!(near(footer[0] + w, 330.0), "{footer:?}");
}

#[test]
fn a_note_icon_stays_on_the_page_with_a_narrow_left_margin() {
    let rect = |margin: f32| {
        let mut d = doc(setup(|p| p.margin_left = margin));
        d.add_text("note", Font::Helvetica, 12.0);
        d.annotate_last(AnnotKind::Note, "n").unwrap();
        let bytes = d.render().unwrap();
        common::assert_conformant(&format!("page_note_{margin}"), &bytes);
        let doc = common::load(&bytes);
        let annots = common::page_annots(&doc, 1);
        assert_eq!(annots.len(), 1);
        common::nums(&doc, annots[0].1.get(b"Rect").unwrap())
    };
    let r = rect(50.0);
    assert!(near(r[0], 25.0) && near(r[2], 45.0), "{r:?}");
    // Under 25 pt the icon no longer fits the margin: it stays on the page, 20 pt wide.
    let r = rect(10.0);
    assert!(near(r[0], 0.0) && near(r[2], 20.0), "{r:?}");
}

#[test]
fn a_note_icon_stays_above_the_bottom_of_the_page() {
    // A 36 pt text area at the very bottom of the page: after a 12 pt line and the paragraph gap the second
    // line's top edge is at 16.8 pt.
    let mut d = doc(setup(|p| {
        p.height = 72.0;
        p.margin_top = 36.0;
        p.margin_bottom = 0.0;
    }));
    d.add_text("first", Font::Helvetica, 12.0);
    d.add_text("note", Font::Helvetica, 12.0);
    d.annotate_last(AnnotKind::Note, "n").unwrap();
    let bytes = d.render().unwrap();
    let doc = common::load(&bytes);
    let rects: Vec<Vec<f32>> = (1..=doc.get_pages().len() as u32)
        .flat_map(|p| common::page_annots(&doc, p))
        .map(|a| common::nums(&doc, a.1.get(b"Rect").unwrap()))
        .collect();
    assert_eq!(rects.len(), 1);
    let r = &rects[0];
    // Clamped: the icon is 20 pt tall, from the bottom edge up to 20 pt.
    assert!(near(r[1], 0.0) && near(r[3], 20.0), "{r:?}");
}

#[test]
fn html_is_sized_to_the_text_width_of_the_page() {
    let page = setup(|p| {
        p.width = 400.0;
        p.margin_left = 20.0;
        p.margin_right = 20.0;
    });
    let mut a = doc(page);
    a.add_html("<table><tr><td>x</td></tr></table>", &HtmlOptions::default()).unwrap();
    let mut b = doc(page);
    b.add_table(Table { column_widths: vec![360.0], header: None, rows: vec![vec!["x".into()]], font_size: 12.0 });
    assert_eq!(a.render().unwrap(), b.render().unwrap());
    // On the default page the same table is 495 pt wide.
    let mut c = Document::new();
    c.add_html("<table><tr><td>x</td></tr></table>", &HtmlOptions::default()).unwrap();
    assert_ne!(a.render().unwrap(), c.render().unwrap());
}

#[test]
fn html_font_size_beyond_the_page_is_a_html_error_with_a_line() {
    // A 100 pt page with 20 pt margins holds text up to 50 pt (60 / 1.2).
    let page = setup(|p| {
        p.height = 100.0;
        p.margin_top = 20.0;
        p.margin_bottom = 20.0;
    });
    let mut d = doc(page);
    d.add_html("<p style=\"font-size: 40pt\">x</p>", &HtmlOptions::default()).unwrap();
    d.render().unwrap();
    for (html, line) in [
        ("<p>a</p>\n<p style=\"font-size: 60pt\">x</p>", 2),
        ("<table style=\"font-size: 60pt\"><tr><td>x</td></tr></table>", 1),
    ] {
        let mut d = doc(page);
        match d.add_html(html, &HtmlOptions::default()) {
            Err(Error::BadHtml(m)) => assert!(m.contains(&format!("line {line}:")) && m.contains("font-size"), "{m}"),
            other => panic!("{html}: {other:?}"),
        }
    }
    // The same size is fine on the default page.
    let mut d = Document::new();
    d.add_html("<p style=\"font-size: 60pt\">x</p>", &HtmlOptions::default()).unwrap();
    d.render().unwrap();
}

#[test]
fn an_hr_keeps_its_thickness_on_a_wide_page() {
    // The line width and scale of the rule: the same on a page 4 times wider than the default.
    let look = |width: f32| {
        let mut d = doc(setup(|p| p.width = width));
        d.add_html("<hr>", &HtmlOptions::default()).unwrap();
        let bytes = d.render().unwrap();
        let mut out: Vec<(String, Vec<f32>)> = Vec::new();
        for op in operations(&bytes).concat() {
            if op.operator == "w" || op.operator == "cm" {
                let mut v: Vec<f32> = op.operands.iter().map(num).collect();
                // The translation depends on the margins only, which do not change.
                v.truncate(4);
                out.push((op.operator, v));
            }
        }
        out
    };
    let narrow = look(595.0);
    assert!(!narrow.is_empty());
    assert_eq!(narrow, look(2400.0));
}

fn text_field(width: f32, height: f32) -> Field {
    Field {
        name: "f".into(),
        kind: FieldKind::Text { value: String::new(), multiline: false },
        width,
        height,
        tooltip: None,
        required: false,
        read_only: false,
    }
}

#[test]
fn a_field_must_fit_the_text_area() {
    // 80 x 80 pt of text area: the default limits (495 x 700) no longer decide.
    let page = setup(|p| {
        p.width = 100.0;
        p.height = 100.0;
        p.margin_top = 10.0;
        p.margin_right = 10.0;
        p.margin_bottom = 10.0;
        p.margin_left = 10.0;
    });
    let render = |f: Field| {
        let mut d = doc(page);
        d.add_field(f);
        d.render()
    };
    render(text_field(80.0, 80.0)).unwrap();
    assert!(matches!(render(text_field(80.5, 20.0)), Err(Error::BadField(_))));
    assert!(matches!(render(text_field(20.0, 80.5)), Err(Error::BadField(_))));
    let mut check = text_field(90.0, 90.0);
    check.kind = FieldKind::Checkbox { checked: false };
    assert!(matches!(render(check), Err(Error::BadField(_))));
    // On the default page the old limits stand: 495 x 700 fits, 496 does not.
    let mut d = Document::new();
    d.add_field(text_field(495.0, 700.0));
    d.render().unwrap();
    let mut d = Document::new();
    d.add_field(text_field(496.0, 20.0));
    assert!(matches!(d.render(), Err(Error::BadField(_))));
}

#[test]
fn the_text_size_ceiling_never_passes_the_font_size_limit() {
    let mut p = setup(|p| {
        p.width = 14_400.0;
        p.height = 14_400.0;
        p.margin_top = 0.0;
        p.margin_right = 0.0;
        p.margin_bottom = 0.0;
        p.margin_left = 0.0;
    });
    let mut d = doc(p);
    d.add_text("W", Font::Helvetica, 1000.0);
    d.render().unwrap();
    let mut d = doc(p);
    d.add_text("W", Font::Helvetica, 1001.0);
    assert!(matches!(d.render(), Err(Error::BadDimension(_))));
    p.height = 842.0;
    let mut d = doc(p);
    d.add_text("W", Font::Helvetica, 701.0); // 842 / 1.2 = 701.67: still bounded by the text height
    d.render().unwrap();
    d.add_text("W", Font::Helvetica, 702.0);
    assert!(matches!(d.render(), Err(Error::BadDimension(_))));
}
