//! Documents that use only the four built-in faces must stay byte-identical across releases: adding custom
//! fonts must not move an object id or change a content stream for them.

use pdfgen_core::{Document, Font, Image, Table};

fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

fn sample() -> Document {
    let mut doc = Document::new();
    doc.add_text("Quarterly report \u{e9}\u{fc}\u{df} (Latin-1) \u{4e2d} \\ ( )", Font::HelveticaBold, 20.0)
        .add_text(&"Totals by region, wrapped over several lines. ".repeat(40), Font::Helvetica, 11.0)
        .add_table(Table {
            column_widths: vec![120.0, 80.0, 120.0],
            header: Some(vec!["Region".into(), "Total".into(), "Note".into()]),
            rows: (0..60).map(|i| vec![format!("North {i}"), format!("{}", i * 37), "a longer cell that wraps".repeat(3)]).collect(),
            font_size: 10.0,
        })
        .add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0)
        .add_page_break()
        .add_text("Appendix", Font::Courier, 10.0)
        .add_text("Last line", Font::CourierBold, 9.0);
    doc
}

#[test]
fn builtin_only_output_is_unchanged() {
    let pdf = sample().render().unwrap();
    // Captured from v0.2.2, before custom fonts existed.
    assert_eq!((pdf.len(), fnv1a64(&pdf)), (10447, 10834924343672536847));
}
