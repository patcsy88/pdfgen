//! S0 of docs/design/pdfa.md: the veraPDF helper really runs the validator, accepts a conforming
//! PDF/A-4 file and rejects a non-conforming one. Skips when `verapdf` is not on `PATH`
//! (fails instead with `PDFGEN_REQUIRE_VERAPDF=1`).

#[path = "common/verapdf.rs"]
mod verapdf;

use pdfgen_core::{Document, Font};

/// The smallest PDF/A-4 file: PDF 2.0, one empty page, XMP with `pdfaid:part` 4 / `pdfaid:rev` 2020,
/// a trailer `/ID` and no fonts, colours or Info dictionary.
fn minimal_pdfa4() -> Vec<u8> {
    let xmp = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
        <x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
        <rdf:Description rdf:about=\"\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\
        <pdfaid:part>4</pdfaid:part><pdfaid:rev>2020</pdfaid:rev></rdf:Description></rdf:RDF></x:xmpmeta>\n\
        <?xpacket end=\"w\"?>";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> >>".to_string(),
        format!("<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream", xmp.len()),
    ];
    let mut out = b"%PDF-2.0\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets {
        tail.push_str(&format!("{o:010} 00000 n \n"));
    }
    tail.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>] >>\nstartxref\n{xref}\n%%EOF\n",
        objs.len() + 1
    ));
    out.extend_from_slice(tail.as_bytes());
    out
}

#[test]
fn conforming_pdfa4_file_has_no_failed_rules() {
    let failures = verapdf::validate(&minimal_pdfa4(), "4", "verapdf_selftest_good");
    assert!(failures.is_empty(), "a conforming PDF/A-4 file must validate: {failures:#?}");
}

#[test]
fn plain_pdfgen_document_fails_pdfa4() {
    if !verapdf::available() {
        return;
    }
    let mut doc = Document::new();
    doc.add_text("Not PDF/A", Font::Helvetica, 12.0);
    let failures = verapdf::validate(&doc.render().unwrap(), "4", "verapdf_selftest_plain");
    assert!(
        failures.iter().any(|f| f.starts_with("6.7.2.1-")),
        "a document with no XMP metadata must fail the PDF/A-4 metadata rule: {failures:#?}"
    );
    assert!(
        failures.iter().any(|f| f.starts_with("6.2.10.4.1-")),
        "an unembedded built-in font must fail the PDF/A-4 font rule: {failures:#?}"
    );
}

#[test]
fn unparseable_file_is_an_error_not_a_pass() {
    if !verapdf::available() {
        return;
    }
    let r = std::panic::catch_unwind(|| verapdf::validate(b"%PDF-2.0\ngarbage", "4", "verapdf_selftest_broken"));
    assert!(r.is_err(), "a file veraPDF cannot parse must not validate");
}
