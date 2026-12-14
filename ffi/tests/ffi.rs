use pdfgen_ffi::*;
use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::process::Command;
use std::ptr;

fn last_error() -> String {
    unsafe { CStr::from_ptr(pdfgen_last_error()).to_string_lossy().into_owned() }
}

fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}

unsafe fn render(doc: *const PdfgenDoc) -> Vec<u8> {
    let mut data: *mut u8 = ptr::null_mut();
    let mut len = 0usize;
    assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_OK, "{}", last_error());
    let v = std::slice::from_raw_parts(data, len).to_vec();
    pdfgen_buffer_free(data, len);
    v
}

fn qpdf_check(name: &str, bytes: &[u8]) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&p, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", p.to_str().unwrap()]).output().expect("qpdf installed");
    assert!(r.status.success(), "{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    p
}

fn npages(p: &PathBuf) -> usize {
    let r = Command::new("qpdf").args(["--show-npages", p.to_str().unwrap()]).output().unwrap();
    String::from_utf8_lossy(&r.stdout).trim().parse().unwrap()
}

#[test]
fn full_report_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("Title").as_ptr(), 1, 20.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("mono").as_ptr(), 2, 10.0), PDFGEN_OK);

        let widths = [60.0f32, 200.0];
        let t = pdfgen_table_new(widths.as_ptr(), 2, 10.0);
        assert!(!t.is_null());
        let h = [cs("Key"), cs("Value")];
        let hp: Vec<*const c_char> = h.iter().map(|c| c.as_ptr()).collect();
        assert_eq!(pdfgen_table_set_header(t, hp.as_ptr(), hp.len()), PDFGEN_OK);
        for i in 0..80 {
            let r = [cs(&format!("k{i}")), cs(&format!("value {i}"))];
            let rp: Vec<*const c_char> = r.iter().map(|c| c.as_ptr()).collect();
            assert_eq!(pdfgen_table_add_row(t, rp.as_ptr(), rp.len()), PDFGEN_OK);
        }
        assert_eq!(pdfgen_doc_add_table(doc, t), PDFGEN_OK);
        pdfgen_table_free(t);

        let px: Vec<u8> = (0..4 * 4 * 3).map(|i| i as u8 * 5).collect();
        assert_eq!(pdfgen_doc_add_image_raw(doc, 4, 4, 3, px.as_ptr(), px.len(), 80.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("last page").as_ptr(), 0, 12.0), PDFGEN_OK);

        let bytes = render(doc);
        pdfgen_doc_free(doc);
        assert!(bytes.starts_with(b"%PDF-2.0"));
        let p = qpdf_check("ffi_report.pdf", &bytes);
        assert!(npages(&p) >= 3);
    }
}

#[test]
fn errors_are_codes_with_messages_not_panics() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(ptr::null_mut(), cs("x").as_ptr(), 0, 12.0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_text(doc, ptr::null(), 0, 12.0), PDFGEN_ERR_NULL);
        let bad_utf8 = CString::new(vec![0xFFu8, 0xFE]).unwrap();
        assert_eq!(pdfgen_doc_add_text(doc, bad_utf8.as_ptr(), 0, 12.0), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_text(doc, cs("x").as_ptr(), 99, 12.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_text(doc, cs("x").as_ptr(), -1, 12.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_text(doc, cs("x").as_ptr(), 0, f32::NAN), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_text(doc, cs("x").as_ptr(), 0, 0.0), PDFGEN_ERR_ARG);

        // Wrong buffer length is rejected by the core, surfaced as CORE with its message.
        let px = [0u8; 5];
        assert_eq!(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px.as_ptr(), px.len(), 50.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("expected 12 bytes"), "{}", last_error());
        assert_eq!(pdfgen_doc_add_image_raw(doc, 2, 2, 4, px.as_ptr(), px.len(), 50.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_image_jpeg(doc, b"nope".as_ptr(), 4, 50.0), PDFGEN_ERR_CORE);
        assert_eq!(pdfgen_doc_add_image_jpeg(doc, ptr::null(), 4, 50.0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_image_png(doc, b"nope".as_ptr(), 4, 50.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("bad png"), "{}", last_error());
        assert_eq!(pdfgen_doc_add_image_png(doc, ptr::null(), 4, 50.0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_image_png(doc, b"nope".as_ptr(), 4, f32::NAN), PDFGEN_ERR_ARG);

        // Table row wider than the table: accepted when building, rejected at render.
        let w = [50.0f32];
        let t = pdfgen_table_new(w.as_ptr(), 1, 10.0);
        let r = [cs("a"), cs("b")];
        let rp: Vec<*const c_char> = r.iter().map(|c| c.as_ptr()).collect();
        assert_eq!(pdfgen_table_add_row(t, rp.as_ptr(), 2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_table(doc, t), PDFGEN_OK);
        pdfgen_table_free(t);
        let sentinel = 0xdead as *mut u8;
        let (mut d, mut l) = (sentinel, 7usize);
        assert_eq!(pdfgen_doc_render(doc, &mut d, &mut l), PDFGEN_ERR_CORE);
        assert!(d.is_null() && l == 0);
        assert!(last_error().contains("more cells than columns"), "{}", last_error());

        // Sizes the core rejects at render time are accepted while building: the FFI only checks finite and > 0.
        let big = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(big, cs("x").as_ptr(), 0, 5000.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_render(big, &mut d, &mut l), PDFGEN_ERR_CORE);
        assert!(d.is_null() && l == 0);
        assert!(last_error().contains("text size"), "{}", last_error());
        pdfgen_doc_free(big);

        assert!(pdfgen_table_new(ptr::null(), 0, 10.0).is_null());
        assert!(pdfgen_table_new(w.as_ptr(), 1, -1.0).is_null());
        // Failure clears whichever out-params are non-NULL, even on early NULL checks.
        let (mut d, mut l) = (sentinel, 7usize);
        assert_eq!(pdfgen_doc_render(ptr::null(), &mut d, &mut l), PDFGEN_ERR_NULL);
        assert!(d.is_null() && l == 0);
        d = sentinel;
        assert_eq!(pdfgen_doc_render(doc, &mut d, ptr::null_mut()), PDFGEN_ERR_NULL);
        assert!(d.is_null());
        l = 7;
        assert_eq!(pdfgen_doc_render(doc, ptr::null_mut(), &mut l), PDFGEN_ERR_NULL);
        assert_eq!(l, 0);

        pdfgen_doc_free(doc);
        pdfgen_doc_free(ptr::null_mut()); // no-op by contract
        pdfgen_table_free(ptr::null_mut());
        pdfgen_buffer_free(ptr::null_mut(), 0);
    }
}

#[test]
fn error_message_is_per_thread() {
    unsafe {
        assert_eq!(pdfgen_doc_add_page_break(ptr::null_mut()), PDFGEN_ERR_NULL);
        let main_msg = last_error();
        let other = std::thread::spawn(|| last_error()).join().unwrap();
        assert_eq!(main_msg, "null doc");
        assert_eq!(other, "", "a fresh thread has no error");
    }
}

// A pdfgen call from another thread-local's destructor can run after this library's own error slot is
// destroyed. Before `try_with`, that panicked twice (once in `set_error`, again in `guard`) and aborted.
#[test]
fn calls_from_a_thread_local_destructor_do_not_panic() {
    struct CallsOnDrop;
    impl Drop for CallsOnDrop {
        fn drop(&mut self) {
            unsafe {
                assert_eq!(pdfgen_doc_add_page_break(ptr::null_mut()), PDFGEN_ERR_NULL);
                // The slot is gone, so there is no message to return; the pointer must still be a valid empty C string.
                assert_eq!(CStr::from_ptr(pdfgen_last_error()).to_bytes(), b"");
            }
        }
    }
    thread_local! {
        static DROPPER: CallsOnDrop = const { CallsOnDrop };
    }
    std::thread::spawn(|| {
        // Registered first, so on Linux it is destroyed after the error slot created by the call below.
        DROPPER.with(|_| {});
        unsafe { pdfgen_doc_add_page_break(ptr::null_mut()) };
    })
    .join()
    .unwrap();
}

#[test]
fn jpeg_through_the_c_abi() {
    // Same minimal valid grayscale JPEG as the core test: 8x8, one flat block.
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x43, 0x00];
    v.extend_from_slice(&[1u8; 64]);
    v.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x08, 0x00, 0x08, 0x01, 0x01, 0x11, 0x00]);
    for class_id in [0x00u8, 0x10] {
        v.extend_from_slice(&[0xFF, 0xC4, 0x00, 0x14, class_id, 0x01]);
        v.extend_from_slice(&[0u8; 15]);
        v.push(0x00);
    }
    v.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x3F, 0xFF, 0xD9]);
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_image_jpeg(doc, v.as_ptr(), v.len(), 64.0), PDFGEN_OK, "{}", last_error());
        let bytes = render(doc);
        pdfgen_doc_free(doc);
        qpdf_check("ffi_jpeg.pdf", &bytes);
    }
}

/// 4x2 RGBA PNG, alpha 40, 100, 160, 220 across each row.
const PNG_HEX: &str = "89504e470d0a1a0a0000000d49484452000000040000000208060000007fa87d630000002749444154789c63606038a161c37022a582e1c4822d0c27ee3030a4000552800229408194137700d5920eb1363860360000000049454e44ae426082";

fn rgba_png() -> Vec<u8> {
    (0..PNG_HEX.len()).step_by(2).map(|i| u8::from_str_radix(&PNG_HEX[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn png_with_alpha_through_the_c_abi() {
    let v = rgba_png();
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_image_png(doc, v.as_ptr(), v.len(), 64.0), PDFGEN_OK, "{}", last_error());
        let bytes = render(doc);
        pdfgen_doc_free(doc);
        qpdf_check("ffi_png.pdf", &bytes);
        assert!(bytes.windows(6).any(|w| w == b"/SMask"), "alpha must become a soft mask");
    }
}

#[test]
fn png_is_held_to_the_content_limit_through_the_c_abi() {
    let v = rgba_png();
    unsafe {
        let doc = pdfgen_doc_new();
        // The PNG decodes to 32 bytes (24 of pixels, 8 of mask): one fits in 40, the next finds 8 left.
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_CONTENT_BYTES, 40), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_image_png(doc, v.as_ptr(), v.len(), 64.0), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_image_png(doc, v.as_ptr(), v.len(), 64.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("would take 32 bytes") && last_error().contains("over the 8 byte limit"), "{}", last_error());
        // The refusal left nothing behind: with room again the same call succeeds and the document renders.
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_CONTENT_BYTES, 1 << 20), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_image_png(doc, v.as_ptr(), v.len(), 64.0), PDFGEN_OK, "{}", last_error());
        let bytes = render(doc);
        pdfgen_doc_free(doc);
        qpdf_check("ffi_png_limit.pdf", &bytes);
    }
}

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><rect x="10" y="5" width="30" height="20" fill="#ff0000" fill-opacity="0.5"/><text x="5" y="45" font-size="8">Hi</text></svg>"##;

#[test]
fn svg_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_svg(doc, SVG.as_ptr(), SVG.len(), 200.0), PDFGEN_OK, "{}", last_error());
        // The text is not NUL-terminated, a link applies to it, and a second svg lands after it.
        assert_eq!(pdfgen_doc_link_last(doc, PDFGEN_LINK_URI, cs("https://example.com").as_ptr()), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_svg(doc, SVG.as_ptr(), SVG.len(), 100.0), PDFGEN_OK);
        let bytes = render(doc);
        pdfgen_doc_free(doc);
        let p = qpdf_check("ffi_svg.pdf", &bytes);
        assert_eq!(npages(&p), 1);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Subtype /Link") && s.contains("/Type /ExtGState"), "link annotation and opacity state");
        // Both blocks are drawn: two clips, 200 x 100 and 100 x 50.
        let mut flate = Command::new("qpdf").args(["--qdf", "--object-streams=disable", p.to_str().unwrap(), "-"]).output().unwrap().stdout;
        flate.retain(|b| *b != b'\r');
        let q = String::from_utf8_lossy(&flate);
        assert!(q.contains("50 692 200 100 re W n"), "{q}");
        assert!(q.contains("50 634 100 50 re W n"), "{q}"); // 692 - 8 pt gap - 50
    }
}

#[test]
fn svg_errors_are_codes_with_messages() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_svg(ptr::null_mut(), SVG.as_ptr(), SVG.len(), 100.0), PDFGEN_ERR_NULL);
        assert_eq!(last_error(), "null doc");
        assert_eq!(pdfgen_doc_add_svg(doc, ptr::null(), 4, 100.0), PDFGEN_ERR_NULL);
        // NULL with length 0 is empty input, which the core rejects as having no root element.
        assert_eq!(pdfgen_doc_add_svg(doc, ptr::null(), 0, 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("no root"), "{}", last_error());
        for w in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(pdfgen_doc_add_svg(doc, SVG.as_ptr(), SVG.len(), w), PDFGEN_ERR_ARG, "width {w}");
            assert!(last_error().contains("svg width"), "{}", last_error());
        }
        // A document the core rejects: the message has the line and the feature; the document is unchanged.
        let bad = "<svg viewBox=\"0 0 10 10\">\n<pattern/></svg>";
        assert_eq!(pdfgen_doc_add_svg(doc, bad.as_ptr(), bad.len(), 100.0), PDFGEN_ERR_CORE);
        let m = last_error();
        assert!(m.contains("line 2") && m.contains("pattern"), "{m}");
        let bad = "<svg viewBox=\"0 0 10 10\"><rect width=\"1\" height=\"1\" fill=\"url(x.svg#g)\"/></svg>";
        assert_eq!(pdfgen_doc_add_svg(doc, bad.as_ptr(), bad.len(), 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("paint server"), "{}", last_error());
        let bad = [0xFFu8, 0xFE, b'<', 0];
        assert_eq!(pdfgen_doc_add_svg(doc, bad.as_ptr(), bad.len(), 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("UTF-16"), "{}", last_error());
        let bad = b"<svg viewBox=\"0 0 1 1\"><text>\xff</text></svg>";
        assert_eq!(pdfgen_doc_add_svg(doc, bad.as_ptr(), bad.len(), 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("UTF-8"), "{}", last_error());
        // Over 8 MiB is rejected before parsing.
        let huge = vec![b' '; (8 << 20) + 1];
        assert_eq!(pdfgen_doc_add_svg(doc, huge.as_ptr(), huge.len(), 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("bytes"), "{}", last_error());
        // None of that added a block: the document is still empty and renders one blank page.
        let bytes = render(doc);
        assert!(!String::from_utf8_lossy(&bytes).contains(" re W n"));
        // A width the core checks at render time (not finite and > 0 is the FFI's only test) is accepted here.
        assert_eq!(pdfgen_doc_add_svg(doc, SVG.as_ptr(), SVG.len(), 1e-40), PDFGEN_OK);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn svg_is_parsed_at_the_call_and_the_input_is_not_kept() {
    unsafe {
        let doc = pdfgen_doc_new();
        let mut buf = SVG.as_bytes().to_vec();
        assert_eq!(pdfgen_doc_add_svg(doc, buf.as_ptr(), buf.len(), 100.0), PDFGEN_OK);
        buf.fill(0); // the caller reuses its buffer
        drop(buf);
        let bytes = render(doc);
        pdfgen_doc_free(doc);
        qpdf_check("ffi_svg_copied.pdf", &bytes);
        assert!(String::from_utf8_lossy(&bytes).contains("/Type /ExtGState"));
    }
}

#[test]
fn the_svgs_of_one_document_share_the_core_s_document_wide_cap() {
    // Shapes that draw nothing but count as elements: a 100 000-element SVG each, so ten reach the cap.
    let svg = format!(r#"<svg viewBox="0 0 1 1">{}</svg>"#, r#"<rect width="1" height="1" display="none"/>"#.repeat(99_999));
    unsafe {
        let doc = pdfgen_doc_new();
        for i in 0..10 {
            assert_eq!(pdfgen_doc_add_svg(doc, svg.as_ptr(), svg.len(), 100.0), PDFGEN_OK, "svg {i}: {}", last_error());
        }
        let before = render(doc);
        let one = br#"<svg viewBox="0 0 1 1"/>"#;
        assert_eq!(pdfgen_doc_add_svg(doc, one.as_ptr(), one.len(), 100.0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("together") && last_error().contains("1000000"), "{}", last_error());
        assert_eq!(render(doc), before, "a refused SVG changed the document");
        pdfgen_doc_free(doc);
    }
}

#[test]
fn version_string() {
    let v = unsafe { CStr::from_ptr(pdfgen_version()) }.to_str().unwrap();
    assert_eq!(v, env!("CARGO_PKG_VERSION"));
}

const FIXTURE_FONT: &[u8] = include_bytes!("fixtures/pdfgen-test.ttf");

#[test]
fn added_fonts_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let other = pdfgen_doc_new();
        let mut code = 7;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK, "{}", last_error());
        assert!(code >= 12, "an added font's code is 12 or more, got {code}");
        let mut second = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut second), PDFGEN_OK);
        assert!(second >= 12 && second != code, "the second font gets its own code, got {second} and {code}");

        // Text in the added font, including characters outside Latin-1.
        let text = cs("ABC \u{416}\u{4E2D}\u{1F600}");
        assert_eq!(pdfgen_doc_add_text(doc, text.as_ptr(), code, 14.0), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_text(doc, text.as_ptr(), 0, 14.0), PDFGEN_OK);

        // A code is per document: `other` holds no font, so the code is out of range there.
        assert_eq!(pdfgen_doc_add_text(other, text.as_ptr(), code, 14.0), PDFGEN_ERR_ARG);
        assert!(last_error().contains("font code out of range"), "{}", last_error());
        assert_eq!(pdfgen_doc_add_text(doc, text.as_ptr(), code.max(second) + 1_000_000, 14.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_text(doc, text.as_ptr(), -1, 14.0), PDFGEN_ERR_ARG);

        let bytes = render(doc);
        let p = qpdf_check("ffi_added_font.pdf", &bytes);
        assert_eq!(npages(&p), 1);
        assert!(bytes.windows(7).any(|w| w == b"/Type0 "), "the used font is embedded");
        pdfgen_doc_free(doc);
        pdfgen_doc_free(other);
    }
}

#[test]
fn add_font_errors_are_codes_and_leave_out_font_at_minus_one() {
    unsafe {
        let doc = pdfgen_doc_new();
        let mut code = 7;
        let junk = [1u8, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(pdfgen_doc_add_font(doc, junk.as_ptr(), junk.len(), &mut code), PDFGEN_ERR_CORE);
        assert_eq!(code, -1);
        assert!(last_error().contains("bad font"), "{}", last_error());
        assert_eq!(pdfgen_doc_add_font(doc, ptr::null(), 0, &mut code), PDFGEN_ERR_CORE, "an empty file is not a font");
        assert_eq!(pdfgen_doc_add_font(doc, ptr::null(), 5, &mut code), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), ptr::null_mut()), PDFGEN_ERR_NULL);
        code = 7;
        assert_eq!(pdfgen_doc_add_font(ptr::null_mut(), FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_ERR_NULL);
        assert_eq!(code, -1, "a NULL doc still leaves -1 in out_font");

        // A failed add does not use up a slot: the next good font works.
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK);
        assert!(code >= 12);

        // The 64-font limit comes back as a core error.
        for _ in 1..64 {
            assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK);
        }
        assert!(code >= 4, "the 64th font still gets a code");
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_ERR_CORE);
        assert_eq!(code, -1);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn a_font_code_from_another_document_is_rejected_even_if_that_document_has_fonts() {
    unsafe {
        let a = pdfgen_doc_new();
        let b = pdfgen_doc_new();
        let (mut ca, mut cb) = (-1, -1);
        assert_eq!(pdfgen_doc_add_font(a, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut ca), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_font(b, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut cb), PDFGEN_OK);
        assert_ne!(ca, cb, "codes are unique across documents, so each one names a single font");
        let t = cs("AB");
        // Each document accepts its own code and rejects the other's, not silently using its own first font.
        assert_eq!(pdfgen_doc_add_text(a, t.as_ptr(), ca, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(b, t.as_ptr(), cb, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(a, t.as_ptr(), cb, 12.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_text(b, t.as_ptr(), ca, 12.0), PDFGEN_ERR_ARG);
        pdfgen_doc_free(a);
        pdfgen_doc_free(b);
    }
}

#[test]
fn pdfa_through_the_c_abi() {
    unsafe {
        // Levels: 0 and 4 only; anything else is an argument error and leaves the level as it was.
        assert_eq!(pdfgen_doc_set_pdfa(ptr::null_mut(), PDFGEN_PDFA_4), PDFGEN_ERR_NULL);
        let doc = pdfgen_doc_new();
        let mut font = -1;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("ABC DEA").as_ptr(), font, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfa(doc, PDFGEN_PDFA_4), PDFGEN_OK, "{}", last_error());
        for bad in [2, -1, 3, 5, i32::MAX, i32::MIN] {
            assert_eq!(pdfgen_doc_set_pdfa(doc, bad), PDFGEN_ERR_ARG, "level {bad}");
            assert!(last_error().contains("PDF/A level"), "{}", last_error());
        }
        let pdfa = render(doc);
        assert!(contains(&pdfa, "<pdfaid:part>4</pdfaid:part>"), "the level survived the rejected values");
        assert!(contains(&pdfa, "/OutputIntents") && contains(&pdfa, "/F5 "));
        assert!(!contains(&pdfa, "/BaseFont /Helvetica"), "no built-in font is written");
        qpdf_check("ffi_pdfa.pdf", &pdfa);

        // A table in the added font validates the same way; a built-in code or a foreign code is refused.
        let widths = [100.0f32];
        let t = pdfgen_table_new(widths.as_ptr(), 1, 10.0);
        let head = [cs("AB")];
        let head_ptrs = [head[0].as_ptr()];
        assert_eq!(pdfgen_table_set_header(t, head_ptrs.as_ptr(), 1), PDFGEN_OK);
        assert_eq!(pdfgen_table_add_row(t, head_ptrs.as_ptr(), 1), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_table_with_font(ptr::null_mut(), t, font), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_table_with_font(doc, ptr::null(), font), PDFGEN_ERR_NULL);
        for builtin in 0..4 {
            assert_eq!(pdfgen_doc_add_table_with_font(doc, t, builtin), PDFGEN_ERR_ARG, "code {builtin}");
            assert!(last_error().contains("pdfgen_doc_add_table"), "{}", last_error());
        }
        assert_eq!(pdfgen_doc_add_table_with_font(doc, t, -1), PDFGEN_ERR_ARG);
        let other = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_table_with_font(other, t, font), PDFGEN_ERR_ARG, "a code of another document");
        assert_eq!(pdfgen_doc_add_table_with_font(doc, t, font), PDFGEN_OK, "{}", last_error());
        let with_table = render(doc);
        assert!(with_table.len() > pdfa.len());
        qpdf_check("ffi_pdfa_table.pdf", &with_table);

        // A built-in table, text or a missing glyph fails render with the core error naming the block.
        assert_eq!(pdfgen_doc_add_table(doc, t), PDFGEN_OK);
        let (mut data, mut len) = (ptr::null_mut(), 0usize);
        assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(data.is_null() && len == 0);
        let e = last_error();
        assert!(e.contains("block 2 (table)") && e.contains("add_table_with_font"), "{e}");

        // Turning PDF/A off writes an ordinary file again.
        assert_eq!(pdfgen_doc_set_pdfa(doc, PDFGEN_PDFA_OFF), PDFGEN_OK);
        let plain = render(doc);
        assert!(!contains(&plain, "pdfaid") && !contains(&plain, "/OutputIntents"));
        assert!(contains(&plain, "/BaseFont /Helvetica"));

        // A missing glyph is a core error too, and a default document never mentions PDF/A.
        let d2 = pdfgen_doc_new();
        let mut f2 = -1;
        assert_eq!(pdfgen_doc_add_font(d2, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut f2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(d2, cs("ABC z").as_ptr(), f2, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfa(d2, PDFGEN_PDFA_4), PDFGEN_OK);
        assert_eq!(pdfgen_doc_render(d2, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(last_error().contains("block 0 (text)") && last_error().contains("U+007A"), "{}", last_error());
        assert_eq!(pdfgen_doc_set_pdfa(d2, PDFGEN_PDFA_OFF), PDFGEN_OK);
        assert!(!contains(&render(d2), "pdfaid"));

        pdfgen_table_free(t);
        pdfgen_doc_free(doc);
        pdfgen_doc_free(other);
        pdfgen_doc_free(d2);
    }
}

/// Table with `ncols` columns and one row.
unsafe fn table_with_columns(ncols: usize) -> *mut PdfgenTable {
    let widths = vec![20.0f32; ncols];
    let t = pdfgen_table_new(widths.as_ptr(), ncols, 10.0);
    assert!(!t.is_null());
    let cells: Vec<CString> = (0..ncols).map(|i| cs(&i.to_string())).collect();
    let ptrs: Vec<*const c_char> = cells.iter().map(|c| c.as_ptr()).collect();
    assert_eq!(pdfgen_table_add_row(t, ptrs.as_ptr(), ptrs.len()), PDFGEN_OK);
    t
}

unsafe fn limit(doc: *const PdfgenDoc, id: i32) -> usize {
    let mut v = 99;
    assert_eq!(pdfgen_doc_get_limit(doc, id, &mut v), PDFGEN_OK, "{}", last_error());
    v
}

#[test]
fn limits_default_to_the_ceilings_and_round_trip() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(limit(doc, PDFGEN_LIMIT_PAGES), 10_000);
        assert_eq!(limit(doc, PDFGEN_LIMIT_CONTENT_BYTES), 256 << 20);
        assert_eq!(limit(doc, PDFGEN_LIMIT_COLUMNS), 256);
        assert_eq!(limit(doc, PDFGEN_LIMIT_FONTS), 64);
        assert_eq!(limit(doc, PDFGEN_LIMIT_FONT_FILE_BYTES), 16 << 20);
        for (id, v) in [(PDFGEN_LIMIT_PAGES, 3), (PDFGEN_LIMIT_CONTENT_BYTES, 1 << 20), (PDFGEN_LIMIT_COLUMNS, 4), (PDFGEN_LIMIT_FONTS, 0), (PDFGEN_LIMIT_FONT_FILE_BYTES, 2048)] {
            assert_eq!(pdfgen_doc_set_limit(doc, id, v), PDFGEN_OK, "{}", last_error());
            assert_eq!(limit(doc, id), v);
        }
        pdfgen_doc_free(doc);
    }
}

#[test]
fn limit_errors_are_codes_and_leave_the_old_value() {
    unsafe {
        let doc = pdfgen_doc_new();
        // Out of range: below the floor, above the ceiling. Reported as an argument error.
        for (id, bad) in [(PDFGEN_LIMIT_PAGES, 0), (PDFGEN_LIMIT_PAGES, 10_001), (PDFGEN_LIMIT_CONTENT_BYTES, 0), (PDFGEN_LIMIT_CONTENT_BYTES, (256 << 20) + 1), (PDFGEN_LIMIT_COLUMNS, 0), (PDFGEN_LIMIT_COLUMNS, 257), (PDFGEN_LIMIT_FONTS, 65), (PDFGEN_LIMIT_FONT_FILE_BYTES, 0), (PDFGEN_LIMIT_FONT_FILE_BYTES, (16 << 20) + 1), (PDFGEN_LIMIT_PAGES, usize::MAX)] {
            let before = limit(doc, id);
            assert_eq!(pdfgen_doc_set_limit(doc, id, bad), PDFGEN_ERR_ARG, "limit {id} value {bad}");
            assert!(last_error().contains("bad limit"), "{}", last_error());
            assert_eq!(limit(doc, id), before);
        }
        assert_eq!(pdfgen_doc_set_limit(doc, 99, 1), PDFGEN_ERR_ARG);
        assert!(last_error().contains("unknown limit"), "{}", last_error());
        assert_eq!(pdfgen_doc_set_limit(doc, -1, 1), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_limit(ptr::null_mut(), PDFGEN_LIMIT_PAGES, 1), PDFGEN_ERR_NULL);

        let mut v = 7;
        assert_eq!(pdfgen_doc_get_limit(doc, 99, &mut v), PDFGEN_ERR_ARG);
        assert_eq!(v, 0, "a failed get leaves 0");
        v = 7;
        assert_eq!(pdfgen_doc_get_limit(ptr::null(), PDFGEN_LIMIT_PAGES, &mut v), PDFGEN_ERR_NULL);
        assert_eq!(v, 0);
        assert_eq!(pdfgen_doc_get_limit(doc, PDFGEN_LIMIT_PAGES, ptr::null_mut()), PDFGEN_ERR_NULL);

        // Fonts already added that do not fit the new value.
        let mut code = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_FONTS, 0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_FONT_FILE_BYTES, FIXTURE_FONT.len() - 1), PDFGEN_ERR_ARG);
        assert_eq!(limit(doc, PDFGEN_LIMIT_FONTS), 64);
        assert_eq!(limit(doc, PDFGEN_LIMIT_FONT_FILE_BYTES), 16 << 20);
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_CONTENT_BYTES, FIXTURE_FONT.len() - 1), PDFGEN_ERR_ARG);
        assert_eq!(limit(doc, PDFGEN_LIMIT_CONTENT_BYTES), 256 << 20);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn lowered_limits_are_enforced_by_add_font_and_render() {
    unsafe {
        // Pages: 2 allowed, a page break twice makes 3.
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_PAGES, 2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        render(doc);
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        let (mut data, mut len): (*mut u8, usize) = (ptr::null_mut(), 0);
        assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(data.is_null() && len == 0);
        assert!(last_error().contains("more than 2 pages"), "{}", last_error());
        pdfgen_doc_free(doc);

        // Columns.
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_COLUMNS, 3), PDFGEN_OK);
        let ok = table_with_columns(3);
        assert_eq!(pdfgen_doc_add_table(doc, ok), PDFGEN_OK);
        pdfgen_table_free(ok);
        render(doc);
        let wide = table_with_columns(4);
        assert_eq!(pdfgen_doc_add_table(doc, wide), PDFGEN_OK);
        pdfgen_table_free(wide);
        assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(last_error().contains("4 columns"), "{}", last_error());
        pdfgen_doc_free(doc);

        // Content bytes.
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_CONTENT_BYTES, 200), PDFGEN_OK);
        let long = cs(&"word ".repeat(2000));
        assert_eq!(pdfgen_doc_add_text(doc, long.as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(last_error().contains("exceed 200 bytes"), "{}", last_error());
        pdfgen_doc_free(doc);

        // Font limits apply when the font is added.
        let doc = pdfgen_doc_new();
        let mut code = 0;
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_FONTS, 1), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_ERR_CORE);
        assert_eq!(code, -1);
        assert!(last_error().contains("at most 1 fonts"), "{}", last_error());
        pdfgen_doc_free(doc);
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_limit(doc, PDFGEN_LIMIT_FONT_FILE_BYTES, FIXTURE_FONT.len() - 1), PDFGEN_OK);
        code = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_ERR_CORE);
        assert_eq!(code, -1);
        assert!(last_error().contains("byte limit"), "{}", last_error());
        pdfgen_doc_free(doc);
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn metadata_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("body").as_ptr(), 0, 12.0), PDFGEN_OK);
        let plain = render(doc);
        assert!(!contains(&plain, "<?xpacket"));

        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("Quarterly <report>").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_AUTHOR, cs("Ann").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_LANGUAGE, cs("en-GB").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_CREATED, cs("2026-11-29T14:45:26+08:00").as_ptr()), PDFGEN_OK);
        let with = render(doc);
        assert!(contains(&with, "Quarterly &lt;report&gt;"));
        assert!(contains(&with, "<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li>"));
        assert!(contains(&with, "/CreationDate (D:20261129144526+08'00)"));
        assert!(contains(&with, "/Lang (en-GB)"));
        qpdf_check("metadata.pdf", &with);

        // Clear with NULL and with "".
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_AUTHOR, cs("").as_ptr()), PDFGEN_OK);
        let cleared = render(doc);
        assert!(!contains(&cleared, "<dc:title>") && !contains(&cleared, "<dc:creator>"));
        assert!(contains(&cleared, "<dc:language>"));
        for f in [PDFGEN_META_LANGUAGE, PDFGEN_META_CREATED] {
            assert_eq!(pdfgen_doc_set_metadata(doc, f, ptr::null()), PDFGEN_OK);
        }
        assert_eq!(render(doc), plain, "all fields cleared renders as a document without metadata");

        // Errors keep the old value.
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("Kept").as_ptr()), PDFGEN_OK);
        let kept = render(doc);
        assert_eq!(pdfgen_doc_set_metadata(doc, 99, cs("x").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_metadata(doc, -1, cs("x").as_ptr()), PDFGEN_ERR_ARG);
        let invalid_value = [0xffu8, 0];
        assert_eq!(pdfgen_doc_set_metadata(doc, 99, invalid_value.as_ptr().cast()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("a\u{1}b").as_ptr()), PDFGEN_ERR_ARG);
        assert!(last_error().contains("bad metadata"), "{}", last_error());
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_LANGUAGE, cs("e").as_ptr()), PDFGEN_ERR_ARG);
        for bad in ["2026-02-30T00:00:00Z", "2026-11-29", "2026-11-29T14:45:26.5Z", "2026-11-29T14:45:26+24:00", "x"] {
            assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_MODIFIED, cs(bad).as_ptr()), PDFGEN_ERR_ARG, "{bad}");
            assert!(last_error().contains("bad metadata"), "{}", last_error());
        }
        let invalid = [0xffu8, 0];
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_set_metadata(ptr::null_mut(), PDFGEN_META_TITLE, cs("x").as_ptr()), PDFGEN_ERR_NULL);
        assert_eq!(render(doc), kept);
        pdfgen_doc_free(doc);
    }
}

/// The PDF with its streams uncompressed (`qpdf --qdf`), as text.
fn qdf_text(name: &str, bytes: &[u8]) -> String {
    let p = qpdf_check(&format!("{name}.pdf"), bytes);
    let out = p.with_extension("qdf");
    let r = Command::new("qpdf").args(["--qdf", "--object-streams=disable", p.to_str().unwrap(), out.to_str().unwrap()]).output().unwrap();
    assert!(r.status.code().is_some_and(|c| c <= 3), "{}", String::from_utf8_lossy(&r.stderr));
    String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned()
}

#[test]
fn headers_and_footers_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let t = cs("body");
        assert_eq!(pdfgen_doc_add_text(doc, t.as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, t.as_ptr(), 0, 12.0), PDFGEN_OK);
        let plain = render(doc);

        // Nothing set, everything set to its default or cleared: unchanged output.
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_CENTER, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 0, 9.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 1, 0), PDFGEN_OK);
        assert_eq!(render(doc), plain);

        // Set: the footer of each page holds its number.
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_CENTER, cs("Page {page} of {pages}").as_ptr()), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_HEADER_LEFT, cs("Title").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 2, 10.0), PDFGEN_OK);
        let with = render(doc);
        let text = qdf_text("ffi_header_footer", &with);
        assert!(text.contains("(Page 1 of 2) Tj"), "{text}");
        assert!(text.contains("(Page 2 of 2) Tj"));
        assert_eq!(text.matches("(Title) Tj").count(), 2);
        assert!(text.contains("/F3 10 Tf"), "footer font is Courier at 10 pt");

        // Numbering: start at 5, skip the first page.
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 5, 1), PDFGEN_OK);
        let text = qdf_text("ffi_header_footer_numbering", &render(doc));
        assert!(!text.contains("Page 5 of 6"));
        assert!(text.contains("(Page 6 of 6) Tj"));
        assert_eq!(text.matches("(Title) Tj").count(), 1);

        // Clearing with NULL and "" restores the plain output.
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_CENTER, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_HEADER_LEFT, cs("").as_ptr()), PDFGEN_OK);
        assert_eq!(render(doc), {
            // Style and numbering stay, but draw nothing.
            plain.clone()
        });

        // Errors keep the old value.
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_RIGHT, cs("{page}").as_ptr()), PDFGEN_OK);
        let kept = render(doc);
        for slot in [-1, 6, 99] {
            assert_eq!(pdfgen_doc_set_page_text(doc, slot, cs("x").as_ptr()), PDFGEN_ERR_ARG, "slot {slot}");
        }
        // The slot is checked before the text: a bad slot with invalid UTF-8 is an argument error.
        let invalid = [0xffu8, 0];
        assert_eq!(pdfgen_doc_set_page_text(doc, 6, invalid.as_ptr().cast()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_RIGHT, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        for bad in ["{pag}", "{", "}", "a\nb", "a\u{1}b", "x".repeat(1025).as_str()] {
            assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_RIGHT, cs(bad).as_ptr()), PDFGEN_ERR_ARG, "{bad:?}");
            assert!(last_error().contains("bad header/footer"), "{}", last_error());
        }
        assert_eq!(pdfgen_doc_set_page_text(ptr::null_mut(), PDFGEN_SLOT_FOOTER_RIGHT, cs("x").as_ptr()), PDFGEN_ERR_NULL);

        // Style: unknown band, unknown font code, size out of range.
        assert_eq!(pdfgen_doc_set_page_band_style(doc, 2, 0, 9.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, -1, 0, 9.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_HEADER, 99, 9.0), PDFGEN_ERR_ARG);
        assert!(last_error().contains("font code out of range"), "{}", last_error());
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_HEADER, -1, 9.0), PDFGEN_ERR_ARG);
        for size in [0.9f32, 20.1, 0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 0, size), PDFGEN_ERR_ARG, "size {size}");
            assert!(last_error().contains("bad header/footer"), "{}", last_error());
        }
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 0, 1.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 0, 20.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(ptr::null_mut(), PDFGEN_BAND_FOOTER, 0, 9.0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 2, 10.0), PDFGEN_OK);

        // Numbering: the cap, with the old values kept.
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 1_000_000, 0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 1_000_001, 1), PDFGEN_ERR_ARG);
        assert!(last_error().contains("bad header/footer"), "{}", last_error());
        assert_eq!(pdfgen_doc_set_page_numbering(ptr::null_mut(), 1, 0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 5, 1), PDFGEN_OK);
        assert_eq!(render(doc), kept);

        // A font from add_font: accepted for a band of this document, rejected for another.
        let other = pdfgen_doc_new();
        let mut code = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut code), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(other, PDFGEN_BAND_HEADER, code, 9.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_HEADER, code, 9.0), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_HEADER_CENTER, cs("{page}").as_ptr()), PDFGEN_OK);
        let bytes = render(doc);
        qpdf_check("ffi_header_font.pdf", &bytes);
        assert!(bytes.windows(7).any(|w| w == b"/Type0 "), "the header font is embedded");
        pdfgen_doc_free(other);

        // A render failure stays a core error: two slots that collide.
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 0, 20.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_LEFT, cs(&"W".repeat(30)).as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_RIGHT, cs(&"W".repeat(30)).as_ptr()), PDFGEN_OK);
        let (mut d, mut l) = (ptr::null_mut(), 0usize);
        assert_eq!(pdfgen_doc_render(doc, &mut d, &mut l), PDFGEN_ERR_CORE);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn page_size_and_margins_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("body").as_ptr(), 0, 12.0), PDFGEN_OK);
        let plain = render(doc);
        assert!(contains(&plain, "/MediaBox [0 0 595 842]"));

        // The default, set explicitly, changes nothing.
        assert_eq!(pdfgen_doc_set_page(doc, 595.0, 842.0, 50.0, 50.0, 50.0, 50.0), PDFGEN_OK, "{}", last_error());
        assert_eq!(render(doc), plain);

        // US Letter with a 72 pt left margin: the media box and the first line follow.
        assert_eq!(pdfgen_doc_set_page(doc, 612.0, 792.0, 36.0, 50.0, 50.0, 72.0), PDFGEN_OK);
        let bytes = render(doc);
        qpdf_check("ffi_page_letter.pdf", &bytes);
        assert!(contains(&bytes, "/MediaBox [0 0 612 792]"));
        let text = qdf_text("ffi_page_letter", &bytes);
        // Top of the line at 792 - 36; the line box is 14.4 tall and the baseline 2.4 above its bottom.
        assert!(text.contains("72.00 744.00 Td"), "{text}");

        // Four different margins: an image is as wide as the text area (612 - 40 - 72 = 500) and its top is at
        // the top margin, so a swapped right/bottom or top/bottom argument changes the matrix.
        let img = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_page(img, 612.0, 792.0, 36.0, 40.0, 60.0, 72.0), PDFGEN_OK);
        let px = [0u8];
        assert_eq!(pdfgen_doc_add_image_raw(img, 1, 1, 1, px.as_ptr(), px.len(), 10000.0), PDFGEN_OK, "{}", last_error());
        let text = qdf_text("ffi_page_margins", &render(img));
        assert!(text.contains("500.00 0 0 500.00 72.00 256.00 cm"), "{text}");
        pdfgen_doc_free(img);

        // A rejected value leaves the old page: out of range sides, margins and a text area that is too small.
        let cases: [[f32; 6]; 8] = [
            [71.0, 842.0, 50.0, 50.0, 50.0, 50.0],
            [595.0, 14401.0, 50.0, 50.0, 50.0, 50.0],
            [f32::NAN, 842.0, 50.0, 50.0, 50.0, 50.0],
            [595.0, 842.0, -1.0, 50.0, 50.0, 50.0],
            [595.0, 842.0, 50.0, f32::NAN, 50.0, 50.0],
            [595.0, 842.0, 50.0, 50.0, f32::INFINITY, 50.0],
            [595.0, 842.0, 50.0, 300.0, 50.0, 300.0],
            [595.0, 100.0, 40.0, 50.0, 40.0, 50.0],
        ];
        for c in cases {
            assert_eq!(pdfgen_doc_set_page(doc, c[0], c[1], c[2], c[3], c[4], c[5]), PDFGEN_ERR_ARG, "{c:?}");
            assert!(last_error().contains("bad dimension"), "{}", last_error());
        }
        assert_eq!(render(doc), bytes);
        assert_eq!(pdfgen_doc_set_page(ptr::null_mut(), 595.0, 842.0, 50.0, 50.0, 50.0, 50.0), PDFGEN_ERR_NULL);

        // HTML added after the page is sized to its text width: a one-column table is as wide as the text area.
        let page = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_page(page, 400.0, 600.0, 20.0, 20.0, 20.0, 20.0), PDFGEN_OK);
        assert_eq!(add_html(page, "<table><tr><td>x</td></tr></table>", 0), PDFGEN_OK, "{}", last_error());
        let text = qdf_text("ffi_page_html", &render(page));
        assert!(text.contains("20.00 ") && text.contains("360.00 "), "{text}");
        pdfgen_doc_free(page);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn links_and_bookmarks_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let t = cs("body");
        let plain = {
            assert_eq!(pdfgen_doc_add_text(doc, t.as_ptr(), 0, 12.0), PDFGEN_OK);
            render(doc)
        };

        // Link the text, name a place on page 2, bookmark it, and link to it from page 2.
        assert_eq!(pdfgen_doc_link_last(doc, PDFGEN_LINK_URI, cs("https://example.com/x").as_ptr()), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_anchor(doc, cs("second").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_bookmark(doc, cs("Second page").as_ptr(), 1), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, t.as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("jump").as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_link_last(doc, PDFGEN_LINK_ANCHOR, cs("second").as_ptr()), PDFGEN_OK, "{}", last_error());
        let bytes = render(doc);
        assert_ne!(bytes, plain);
        let text = qdf_text("ffi_links", &bytes);
        assert!(text.contains("/Subtype /Link"), "{text}");
        assert!(text.contains("/URI (https://example.com/x)"));
        assert!(text.contains("/Title (Second page)"));
        assert!(text.contains("/PageMode /UseOutlines"));
        assert_eq!(text.matches("/Subtype /Link").count(), 2);

        // Rejected links leave the document unchanged and say why.
        let kept = render(doc);
        assert_eq!(pdfgen_doc_link_last(doc, PDFGEN_LINK_URI, cs("http://again").as_ptr()), PDFGEN_ERR_ARG, "already a link");
        assert!(last_error().contains("bad link"), "{}", last_error());
        assert_eq!(pdfgen_doc_link_last(doc, 2, cs("http://a").as_ptr()), PDFGEN_ERR_ARG, "unknown kind");
        assert_eq!(pdfgen_doc_link_last(doc, -1, cs("http://a").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(render(doc), kept);
        let fresh = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_URI, cs("http://a").as_ptr()), PDFGEN_ERR_ARG, "no block");
        assert_eq!(pdfgen_doc_add_text(fresh, t.as_ptr(), 0, 12.0), PDFGEN_OK);
        for bad in ["javascript:alert(1)", "example.com", "http:", "http://a b", "http://caf\u{e9}", ""] {
            assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_URI, cs(bad).as_ptr()), PDFGEN_ERR_ARG, "{bad:?}");
        }
        assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_ANCHOR, cs("bad name").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_page_break(fresh), PDFGEN_OK);
        assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_URI, cs("http://a").as_ptr()), PDFGEN_ERR_ARG, "page break");

        // Argument errors.
        let invalid = [0xffu8, 0];
        assert_eq!(pdfgen_doc_add_anchor(ptr::null_mut(), cs("a").as_ptr()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_anchor(fresh, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_anchor(fresh, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_bookmark(ptr::null_mut(), cs("a").as_ptr(), 1), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_bookmark(fresh, ptr::null(), 1), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_bookmark(fresh, invalid.as_ptr().cast(), 1), PDFGEN_ERR_UTF8);
        for level in [-1, 0, 9, 256, i32::MAX] {
            assert_eq!(pdfgen_doc_add_bookmark(fresh, cs("a").as_ptr(), level), PDFGEN_ERR_ARG, "level {level}");
        }
        assert_eq!(pdfgen_doc_link_last(ptr::null_mut(), PDFGEN_LINK_URI, cs("http://a").as_ptr()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_URI, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_link_last(fresh, PDFGEN_LINK_URI, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);

        // What only render can see fails render with the core error.
        let broken = |build: &dyn Fn(*mut PdfgenDoc)| {
            let d = pdfgen_doc_new();
            build(d);
            let mut data = ptr::null_mut();
            let mut len = 0usize;
            let rc = pdfgen_doc_render(d, &mut data, &mut len);
            pdfgen_doc_free(d);
            rc
        };
        assert_eq!(broken(&|d| { pdfgen_doc_add_anchor(d, cs("a").as_ptr()); pdfgen_doc_add_anchor(d, cs("a").as_ptr()); }), PDFGEN_ERR_CORE, "duplicate anchor");
        assert_eq!(broken(&|d| { pdfgen_doc_add_text(d, t.as_ptr(), 0, 12.0); pdfgen_doc_link_last(d, PDFGEN_LINK_ANCHOR, cs("nowhere").as_ptr()); }), PDFGEN_ERR_CORE, "missing anchor");
        assert_eq!(broken(&|d| { pdfgen_doc_add_bookmark(d, cs("a").as_ptr(), 2); }), PDFGEN_ERR_CORE, "first bookmark level 2");
        assert_eq!(broken(&|d| { pdfgen_doc_add_bookmark(d, cs("").as_ptr(), 1); }), PDFGEN_ERR_CORE, "empty title");

        pdfgen_doc_free(fresh);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn pdfua_through_the_c_abi() {
    unsafe {
        // Levels: 0 and 2 only; anything else is an argument error and leaves the level as it was.
        assert_eq!(pdfgen_doc_set_pdfua(ptr::null_mut(), PDFGEN_PDFUA_2), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_heading_last(ptr::null_mut(), 1), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_alt_last(ptr::null_mut(), cs("a").as_ptr()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_artifact_last(ptr::null_mut()), PDFGEN_ERR_NULL);

        let doc = pdfgen_doc_new();
        let mut font = -1;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("ABC report").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_LANGUAGE, cs("en-GB").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfua(doc, PDFGEN_PDFUA_2), PDFGEN_OK, "{}", last_error());
        for bad in [1, -1, 3, 4, i32::MAX, i32::MIN] {
            assert_eq!(pdfgen_doc_set_pdfua(doc, bad), PDFGEN_ERR_ARG, "level {bad}");
            assert!(last_error().contains("PDF/UA level"), "{}", last_error());
        }

        // No block yet: every role is refused with the core message.
        assert_eq!(pdfgen_doc_heading_last(doc, 1), PDFGEN_ERR_ARG);
        assert!(last_error().contains("there is no block"), "{}", last_error());
        assert_eq!(pdfgen_doc_alt_last(doc, cs("a").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_artifact_last(doc), PDFGEN_ERR_ARG);

        // A heading, a paragraph, an image with alt text and a decorative image.
        assert_eq!(pdfgen_doc_add_text(doc, cs("ABC DEA").as_ptr(), font, 18.0), PDFGEN_OK);
        for bad in [-1, 0, 7, 256, i32::MAX, i32::MIN] {
            assert_eq!(pdfgen_doc_heading_last(doc, bad), PDFGEN_ERR_ARG, "level {bad}");
            assert!(last_error().contains("1 to 6"), "{}", last_error());
        }
        assert_eq!(pdfgen_doc_alt_last(doc, cs("text takes no alt").as_ptr()), PDFGEN_ERR_ARG);
        assert!(last_error().contains("is not"), "{}", last_error());
        assert_eq!(pdfgen_doc_heading_last(doc, 1), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_heading_last(doc, 2), PDFGEN_ERR_ARG, "already has a role");
        assert!(last_error().contains("already has a role"), "{}", last_error());
        assert_eq!(pdfgen_doc_artifact_last(doc), PDFGEN_ERR_ARG, "a different role");
        assert_eq!(pdfgen_doc_add_text(doc, cs("BCD ECA").as_ptr(), font, 12.0), PDFGEN_OK);

        let px = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
        assert_eq!(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px.as_ptr(), px.len(), 50.0), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_heading_last(doc, 1), PDFGEN_ERR_ARG, "an image is not text");
        let invalid = [0xffu8, 0];
        assert_eq!(pdfgen_doc_alt_last(doc, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_alt_last(doc, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        for bad in ["", "   ", "bell\u{7}"] {
            assert_eq!(pdfgen_doc_alt_last(doc, cs(bad).as_ptr()), PDFGEN_ERR_ARG, "{bad:?}");
            assert!(last_error().contains("alternative text"), "{}", last_error());
        }
        let too_long = "a".repeat(1025);
        assert_eq!(pdfgen_doc_alt_last(doc, cs(&too_long).as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_alt_last(doc, cs("A grey gradient").as_ptr()), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_alt_last(doc, cs("again").as_ptr()), PDFGEN_ERR_ARG, "already has a role");
        assert_eq!(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px.as_ptr(), px.len(), 50.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_artifact_last(doc), PDFGEN_OK, "{}", last_error());
        assert_eq!(pdfgen_doc_add_page_break(doc), PDFGEN_OK);
        assert_eq!(pdfgen_doc_artifact_last(doc), PDFGEN_ERR_ARG, "page break");
        assert_eq!(pdfgen_doc_alt_last(doc, cs("a").as_ptr()), PDFGEN_ERR_ARG, "page break");

        let tagged = render(doc);
        assert!(contains(&tagged, "/StructTreeRoot") && contains(&tagged, "/MarkInfo"));
        assert!(contains(&tagged, "pdfuaid:part") && contains(&tagged, "/Alt (A grey gradient)"));
        qpdf_check("ffi_pdfua.pdf", &tagged);

        // Roles are ignored when PDF/UA is off, and the level can be turned off again.
        assert_eq!(pdfgen_doc_set_pdfua(doc, PDFGEN_PDFUA_OFF), PDFGEN_OK);
        let plain = render(doc);
        assert!(!contains(&plain, "/StructTreeRoot") && !contains(&plain, "pdfuaid"));
        assert_eq!(pdfgen_doc_set_pdfua(doc, PDFGEN_PDFUA_2), PDFGEN_OK);

        // A document that cannot conform fails render with the core error naming the block.
        let (mut data, mut len) = (ptr::null_mut(), 0usize);
        let d2 = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_pdfua(d2, PDFGEN_PDFUA_2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(d2, cs("built-in").as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_render(d2, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(data.is_null() && len == 0);
        assert!(last_error().contains("block 0 (text)"), "{}", last_error());

        let d3 = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_pdfua(d3, PDFGEN_PDFUA_2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_image_raw(d3, 2, 2, 3, px.as_ptr(), px.len(), 50.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_render(d3, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(last_error().contains("no title") || last_error().contains("block 0 (image)"), "{}", last_error());

        pdfgen_doc_free(doc);
        pdfgen_doc_free(d2);
        pdfgen_doc_free(d3);
    }
}

#[test]
fn annotations_and_fields_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let invalid = [0xffu8, 0];
        let body = cs("A paragraph to mark.");
        let tip = cs("tip");

        // Null and UTF-8 errors.
        assert_eq!(pdfgen_doc_annotate_last(ptr::null_mut(), PDFGEN_ANNOT_NOTE, cs("n").as_ptr()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        let n = cs("n");
        assert_eq!(pdfgen_doc_add_text_field(ptr::null_mut(), n.as_ptr(), ptr::null(), 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_text_field(doc, ptr::null(), ptr::null(), 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_text_field(doc, invalid.as_ptr().cast(), ptr::null(), 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), invalid.as_ptr().cast(), 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), ptr::null(), 100.0, 20.0, 0, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_checkbox(ptr::null_mut(), n.as_ptr(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_checkbox(doc, ptr::null(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_checkbox(doc, invalid.as_ptr().cast(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_radio(ptr::null_mut(), n.as_ptr(), n.as_ptr(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_radio(doc, ptr::null(), n.as_ptr(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_radio(doc, n.as_ptr(), ptr::null(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_radio(doc, n.as_ptr(), invalid.as_ptr().cast(), 0, 12.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        let opts = [cs("a"), cs("b")];
        let op: Vec<*const c_char> = opts.iter().map(|c| c.as_ptr()).collect();
        assert_eq!(pdfgen_doc_add_dropdown(ptr::null_mut(), n.as_ptr(), op.as_ptr(), 2, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_dropdown(doc, ptr::null(), op.as_ptr(), 2, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), ptr::null(), 2, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        let bad_opts: [*const c_char; 2] = [opts[0].as_ptr(), invalid.as_ptr().cast()];
        assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), bad_opts.as_ptr(), 2, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        let null_opt: [*const c_char; 2] = [opts[0].as_ptr(), ptr::null()];
        assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), null_opt.as_ptr(), 2, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_NULL);

        // Size, flag and index arguments are checked at once.
        for bad in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), ptr::null(), bad, 20.0, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), ptr::null(), 100.0, bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_checkbox(doc, n.as_ptr(), 0, bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_radio(doc, n.as_ptr(), n.as_ptr(), 0, bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), op.as_ptr(), 2, -1, bad, 20.0, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
        }
        for flags in [8, -1, 1 << 20] {
            assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), ptr::null(), 100.0, 20.0, flags, ptr::null()), PDFGEN_ERR_ARG, "{flags}");
        }
        assert_eq!(pdfgen_doc_add_checkbox(doc, n.as_ptr(), 0, 12.0, PDFGEN_FIELD_FLAG_MULTILINE, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_radio(doc, n.as_ptr(), n.as_ptr(), 0, 12.0, PDFGEN_FIELD_FLAG_MULTILINE, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), op.as_ptr(), 2, -1, 100.0, 20.0, PDFGEN_FIELD_FLAG_MULTILINE, ptr::null()), PDFGEN_ERR_ARG);
        for sel in [-2, i32::MIN] {
            assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), op.as_ptr(), 2, sel, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_ARG, "{sel}");
        }
        // None of the failures added a field.
        assert!(!contains(&render(doc), "/AcroForm"));

        // Annotations: kinds, targets, refusals leave the document unchanged.
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, cs("n").as_ptr()), PDFGEN_ERR_ARG, "no block");
        assert!(last_error().contains("bad annotation"), "{}", last_error());
        assert_eq!(pdfgen_doc_add_text(doc, body.as_ptr(), 0, 12.0), PDFGEN_OK);
        let plain = render(doc);
        for kind in [4, -1] {
            assert_eq!(pdfgen_doc_annotate_last(doc, kind, cs("x").as_ptr()), PDFGEN_ERR_ARG, "kind {kind}");
        }
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_HIGHLIGHT, cs("").as_ptr()), PDFGEN_ERR_ARG, "empty");
        let long = cs(&"x".repeat(4097));
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_HIGHLIGHT, long.as_ptr()), PDFGEN_ERR_ARG, "too long");
        assert_eq!(render(doc), plain);
        for (kind, name) in [(PDFGEN_ANNOT_HIGHLIGHT, "/Highlight"), (PDFGEN_ANNOT_UNDERLINE, "/Underline"), (PDFGEN_ANNOT_STRIKEOUT, "/StrikeOut"), (PDFGEN_ANNOT_NOTE, "/Text")] {
            assert_eq!(pdfgen_doc_annotate_last(doc, kind, cs("c").as_ptr()), PDFGEN_OK, "{name}: {}", last_error());
        }
        let before = render(doc);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, cs("again").as_ptr()), PDFGEN_ERR_ARG, "repeated kind");
        assert_eq!(render(doc), before);
        let text = qdf_text("ffi_annots", &before);
        for name in ["/Subtype /Highlight", "/Subtype /Underline", "/Subtype /StrikeOut", "/Subtype /Text"] {
            assert!(text.contains(name), "{name}");
        }

        // A note on an image; a markup on an image is refused.
        let px: Vec<u8> = (0..2 * 2 * 3).map(|i| i as u8).collect();
        assert_eq!(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px.as_ptr(), px.len(), 40.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_HIGHLIGHT, cs("c").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, cs("c").as_ptr()), PDFGEN_OK);

        // A form: text, check box, radio group, drop-down.
        let flags = PDFGEN_FIELD_FLAG_REQUIRED | PDFGEN_FIELD_FLAG_READONLY;
        assert_eq!(pdfgen_doc_add_text_field(doc, cs("full_name").as_ptr(), cs("Ann").as_ptr(), 200.0, 20.0, flags, tip.as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text_field(doc, cs("notes").as_ptr(), ptr::null(), 300.0, 60.0, PDFGEN_FIELD_FLAG_MULTILINE, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_checkbox(doc, cs("agree").as_ptr(), 1, 14.0, 0, tip.as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_radio(doc, cs("size").as_ptr(), cs("small").as_ptr(), 0, 14.0, 0, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_radio(doc, cs("size").as_ptr(), cs("large").as_ptr(), 1, 14.0, 0, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_dropdown(doc, cs("colour").as_ptr(), op.as_ptr(), 2, 1, 150.0, 20.0, 0, ptr::null()), PDFGEN_OK);
        let bytes = render(doc);
        let p = qpdf_check("ffi_form.pdf", &bytes);
        let text = qdf_text("ffi_form", &bytes);
        assert!(text.contains("/AcroForm"), "{text}");
        for name in ["full_name", "notes", "agree", "size", "colour"] {
            assert!(text.contains(&format!("/T ({name})")), "{name}");
        }
        assert!(text.contains("/TU (tip)"));
        assert_eq!(npages(&p), 1);

        // Rules only render can see fail it with the core error and name the field.
        let broken = |build: &dyn Fn(*mut PdfgenDoc)| {
            let d = pdfgen_doc_new();
            build(d);
            let mut data = ptr::null_mut();
            let mut len = 0usize;
            let rc = pdfgen_doc_render(d, &mut data, &mut len);
            assert!(data.is_null() && len == 0);
            pdfgen_doc_free(d);
            rc
        };
        assert_eq!(broken(&|d| { pdfgen_doc_add_text_field(d, cs("a.b").as_ptr(), ptr::null(), 100.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "dot");
        assert!(last_error().contains("bad field"), "{}", last_error());
        assert_eq!(broken(&|d| { pdfgen_doc_add_text_field(d, cs("").as_ptr(), ptr::null(), 100.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "empty name");
        assert_eq!(broken(&|d| { pdfgen_doc_add_text_field(d, n.as_ptr(), ptr::null(), 5.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "narrow");
        assert_eq!(broken(&|d| { pdfgen_doc_add_text_field(d, n.as_ptr(), ptr::null(), 600.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "wider than the page");
        assert_eq!(broken(&|d| { pdfgen_doc_add_checkbox(d, n.as_ptr(), 0, 12.0, 0, ptr::null()); pdfgen_doc_add_checkbox(d, n.as_ptr(), 0, 12.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "duplicate name");
        assert_eq!(broken(&|d| { pdfgen_doc_add_text_field(d, n.as_ptr(), cs("a\nb").as_ptr(), 100.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "LF in a single-line value");
        assert_eq!(broken(&|d| { pdfgen_doc_add_dropdown(d, n.as_ptr(), op.as_ptr(), 2, 2, 100.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "selected out of range");
        assert_eq!(broken(&|d| { pdfgen_doc_add_dropdown(d, n.as_ptr(), ptr::null(), 0, -1, 100.0, 20.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "no options");
        assert_eq!(broken(&|d| {
            pdfgen_doc_add_radio(d, n.as_ptr(), cs("a").as_ptr(), 1, 12.0, 0, ptr::null());
            pdfgen_doc_add_radio(d, n.as_ptr(), cs("b").as_ptr(), 1, 12.0, 0, ptr::null());
        }), PDFGEN_ERR_CORE, "two selected radios");
        assert_eq!(broken(&|d| {
            pdfgen_doc_add_radio(d, n.as_ptr(), cs("a").as_ptr(), 0, 12.0, 0, ptr::null());
            pdfgen_doc_add_radio(d, n.as_ptr(), cs("a").as_ptr(), 0, 12.0, 0, ptr::null());
        }), PDFGEN_ERR_CORE, "repeated export value");
        // PDF/A refuses every field; PDF/UA refuses a field with no tooltip.
        assert_eq!(broken(&|d| { pdfgen_doc_set_pdfa(d, PDFGEN_PDFA_4); pdfgen_doc_add_checkbox(d, n.as_ptr(), 0, 12.0, 0, tip.as_ptr()); }), PDFGEN_ERR_CORE, "pdfa");

        pdfgen_doc_free(doc);
    }
}

unsafe fn add_html(doc: *mut PdfgenDoc, html: &str, flags: i32) -> i32 {
    pdfgen_doc_add_html(doc, html.as_ptr(), html.len(), flags)
}

#[test]
fn list_boxes_push_buttons_and_signature_fields_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let n = cs("n");
        let invalid = [0xffu8, 0];
        let opts = [cs("a"), cs("b"), cs("c")];
        let op: Vec<*const c_char> = opts.iter().map(|c| c.as_ptr()).collect();
        let sel: [i32; 2] = [2, 0];
        let url = cs("https://example.com/post");
        let caption = cs("Send");
        let tip = cs("tip");
        let multi = PDFGEN_FIELD_FLAG_MULTISELECT;

        // NULL and UTF-8 arguments.
        let lb = |d, name, o: *const *const c_char, k, s: *const i32, ns, w, flags, t| pdfgen_doc_add_listbox(d, name, o, k, s, ns, w, 60.0, flags, t);
        assert_eq!(lb(ptr::null_mut(), n.as_ptr(), op.as_ptr(), 3, sel.as_ptr(), 2, 100.0, multi, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(lb(doc, ptr::null(), op.as_ptr(), 3, sel.as_ptr(), 2, 100.0, multi, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(lb(doc, n.as_ptr(), ptr::null(), 3, sel.as_ptr(), 2, 100.0, multi, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, ptr::null(), 2, 100.0, multi, ptr::null()), PDFGEN_ERR_NULL, "selected is NULL but n_selected is 2");
        assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, sel.as_ptr(), usize::MAX, 100.0, multi, ptr::null()), PDFGEN_ERR_ARG, "no array has that many elements");
        let bad_opts: [*const c_char; 2] = [opts[0].as_ptr(), invalid.as_ptr().cast()];
        assert_eq!(lb(doc, n.as_ptr(), bad_opts.as_ptr(), 2, ptr::null(), 0, 100.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, ptr::null(), 0, 100.0, 0, invalid.as_ptr().cast()), PDFGEN_ERR_UTF8);
        let pb = |d, name, c, a, t: *const c_char, w, flags, tt| pdfgen_doc_add_push_button(d, name, c, a, t, w, 24.0, flags, tt);
        assert_eq!(pb(ptr::null_mut(), n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_SUBMIT, url.as_ptr(), 100.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pb(doc, ptr::null(), caption.as_ptr(), PDFGEN_BUTTON_SUBMIT, url.as_ptr(), 100.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pb(doc, n.as_ptr(), ptr::null(), PDFGEN_BUTTON_SUBMIT, url.as_ptr(), 100.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pb(doc, n.as_ptr(), invalid.as_ptr().cast(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_URI, invalid.as_ptr().cast(), 100.0, 0, ptr::null()), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_add_signature_field(ptr::null_mut(), n.as_ptr(), 100.0, 40.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_signature_field(doc, ptr::null(), 100.0, 40.0, 0, ptr::null()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_signature_field(doc, invalid.as_ptr().cast(), 100.0, 40.0, 0, ptr::null()), PDFGEN_ERR_UTF8);

        // Action ids and their targets.
        for (action, target) in [(PDFGEN_BUTTON_NONE, &url), (PDFGEN_BUTTON_RESET, &url)] {
            assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), action, target.as_ptr(), 100.0, 0, ptr::null()), PDFGEN_ERR_ARG, "action {action} takes no target");
        }
        for action in [PDFGEN_BUTTON_SUBMIT, PDFGEN_BUTTON_URI] {
            assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), action, ptr::null(), 100.0, 0, ptr::null()), PDFGEN_ERR_NULL, "action {action} needs a target");
        }
        for action in [4, -1, i32::MAX, i32::MIN] {
            assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), action, ptr::null(), 100.0, 0, ptr::null()), PDFGEN_ERR_ARG, "action {action}");
        }

        // Sizes, flags and indexes.
        for bad in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, ptr::null(), 0, bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_signature_field(doc, n.as_ptr(), bad, 40.0, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
            assert_eq!(pdfgen_doc_add_signature_field(doc, n.as_ptr(), 100.0, bad, 0, ptr::null()), PDFGEN_ERR_ARG, "{bad}");
        }
        for flags in [16, -1, 1 << 20, PDFGEN_FIELD_FLAG_MULTILINE] {
            assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, ptr::null(), 0, 100.0, flags, ptr::null()), PDFGEN_ERR_ARG, "list box {flags}");
        }
        for sel in [[-1i32, 0], [0, i32::MIN]] {
            assert_eq!(lb(doc, n.as_ptr(), op.as_ptr(), 3, sel.as_ptr(), 2, 100.0, multi, ptr::null()), PDFGEN_ERR_ARG, "{sel:?}");
        }
        // MULTISELECT is for list boxes only.
        assert_eq!(pdfgen_doc_add_text_field(doc, n.as_ptr(), ptr::null(), 100.0, 20.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_checkbox(doc, n.as_ptr(), 0, 12.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_radio(doc, n.as_ptr(), n.as_ptr(), 0, 12.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_dropdown(doc, n.as_ptr(), op.as_ptr(), 3, -1, 100.0, 20.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pb(doc, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, PDFGEN_FIELD_FLAG_MULTILINE, ptr::null()), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_add_signature_field(doc, n.as_ptr(), 100.0, 40.0, multi, ptr::null()), PDFGEN_ERR_ARG);
        // None of the failures added a field.
        assert!(!contains(&render(doc), "/AcroForm"));

        // Valid ones, every action and flag.
        let flags = PDFGEN_FIELD_FLAG_REQUIRED | PDFGEN_FIELD_FLAG_READONLY;
        assert_eq!(lb(doc, cs("size").as_ptr(), op.as_ptr(), 3, sel.as_ptr(), 1, 100.0, 0, tip.as_ptr()), PDFGEN_OK, "{}", last_error());
        assert_eq!(lb(doc, cs("extras").as_ptr(), op.as_ptr(), 3, sel.as_ptr(), 2, 100.0, multi | flags, ptr::null()), PDFGEN_OK);
        assert_eq!(lb(doc, cs("none").as_ptr(), op.as_ptr(), 3, ptr::null(), 0, 100.0, 0, ptr::null()), PDFGEN_OK);
        assert_eq!(pb(doc, cs("send").as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_SUBMIT, url.as_ptr(), 100.0, 0, tip.as_ptr()), PDFGEN_OK);
        assert_eq!(pb(doc, cs("reset").as_ptr(), cs("Reset").as_ptr(), PDFGEN_BUTTON_RESET, ptr::null(), 100.0, flags, ptr::null()), PDFGEN_OK);
        assert_eq!(pb(doc, cs("help").as_ptr(), cs("Help").as_ptr(), PDFGEN_BUTTON_URI, cs("https://example.com/h").as_ptr(), 100.0, 0, ptr::null()), PDFGEN_OK);
        assert_eq!(pb(doc, cs("noop").as_ptr(), cs("Nothing").as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, 0, ptr::null()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_signature_field(doc, cs("sig").as_ptr(), 200.0, 50.0, PDFGEN_FIELD_FLAG_REQUIRED, tip.as_ptr()), PDFGEN_OK);
        let bytes = render(doc);
        let text = qdf_text("ffi_new_fields", &bytes);
        let flat: String = text.split_whitespace().collect();
        for want in [
            "/FT/Ch", "/Ff2097155", "/I[02]", "/I[2]", "/TI0", "/FT/Btn", "/Ff65536", "/Ff65539", "/MK<</BC[0]/BG[0.75]/CA(Send)", "/S/SubmitForm", "/FS/URL",
            "/F(https://example.com/post)", "/S/ResetForm", "/S/URI", "/URI(https://example.com/h)", "/FT/Sig", "/Ff2",
        ] {
            assert!(flat.contains(want), "{want} is not in\n{text}");
        }
        assert!(!flat.contains("/JavaScript") && !flat.contains("/JS") && !flat.contains("/SigFlags"));
        pdfgen_doc_free(doc);

        // Rules that only render sees: the core error, in pdfgen_last_error, and no output.
        let broken = |build: &dyn Fn(*mut PdfgenDoc)| {
            let d = pdfgen_doc_new();
            build(d);
            let mut data = ptr::null_mut();
            let mut len = 0usize;
            let rc = pdfgen_doc_render(d, &mut data, &mut len);
            assert!(data.is_null() && len == 0);
            pdfgen_doc_free(d);
            rc
        };
        let many: Vec<CString> = (0..257).map(|i| cs(&format!("o{i}"))).collect();
        let many_p: Vec<*const c_char> = many.iter().map(|c| c.as_ptr()).collect();
        let ctrl = cs("Go\nnow");
        let evil = [cs("javascript:app.alert(1)"), cs("file:///etc/passwd"), cs("data:text/html,x"), cs("https://example.com/a b")];
        for (action, label) in [(PDFGEN_BUTTON_URI, "uri"), (PDFGEN_BUTTON_SUBMIT, "submit")] {
            for u in &evil {
                assert_eq!(broken(&|d| { pdfgen_doc_add_push_button(d, n.as_ptr(), caption.as_ptr(), action, u.as_ptr(), 100.0, 24.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "{label} {u:?}");
                assert!(last_error().contains("bad field") && last_error().contains("button action"), "{}", last_error());
            }
        }
        let mail = cs("mailto:a@example.com");
        assert_eq!(broken(&|d| { pdfgen_doc_add_push_button(d, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_SUBMIT, mail.as_ptr(), 100.0, 24.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "submit to mailto");
        assert_eq!(broken(&|d| { pdfgen_doc_add_push_button(d, n.as_ptr(), ctrl.as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, 24.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "control character");
        assert_eq!(broken(&|d| { pdfgen_doc_add_push_button(d, n.as_ptr(), cs("").as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, 24.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "empty caption");
        assert_eq!(broken(&|d| { lb(d, n.as_ptr(), many_p.as_ptr(), 257, ptr::null(), 0, 100.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "257 options");
        assert_eq!(broken(&|d| { lb(d, n.as_ptr(), op.as_ptr(), 3, [1, 1].as_ptr(), 2, 100.0, multi, ptr::null()); }), PDFGEN_ERR_CORE, "duplicate index");
        assert_eq!(broken(&|d| { lb(d, n.as_ptr(), op.as_ptr(), 3, [3].as_ptr(), 1, 100.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "index out of range");
        assert_eq!(broken(&|d| { lb(d, n.as_ptr(), op.as_ptr(), 3, [0, 1].as_ptr(), 2, 100.0, 0, ptr::null()); }), PDFGEN_ERR_CORE, "two selected without MULTISELECT");
        assert_eq!(broken(&|d| {
            pdfgen_doc_add_text_field(d, n.as_ptr(), ptr::null(), 100.0, 20.0, 0, ptr::null());
            pdfgen_doc_add_signature_field(d, n.as_ptr(), 100.0, 40.0, 0, ptr::null());
        }), PDFGEN_ERR_CORE, "a signature field named like a text field");
        assert!(last_error().contains("used by another field"), "{}", last_error());
        // PDF/A refuses every field; PDF/UA a list box and a push button, but not a signature field with a tooltip.
        assert_eq!(broken(&|d| { pdfgen_doc_set_pdfa(d, PDFGEN_PDFA_4); pdfgen_doc_add_signature_field(d, n.as_ptr(), 100.0, 40.0, 0, tip.as_ptr()); }), PDFGEN_ERR_CORE, "pdfa");
        assert_eq!(broken(&|d| { pdfgen_doc_set_metadata(d, PDFGEN_META_TITLE, cs("Order form").as_ptr()); pdfgen_doc_set_metadata(d, PDFGEN_META_LANGUAGE, cs("en").as_ptr()); pdfgen_doc_set_pdfua(d, PDFGEN_PDFUA_2); pdfgen_doc_add_push_button(d, n.as_ptr(), caption.as_ptr(), PDFGEN_BUTTON_NONE, ptr::null(), 100.0, 24.0, 0, tip.as_ptr()); }), PDFGEN_ERR_CORE, "ua button");
        assert!(last_error().contains("Helvetica"), "{}", last_error());
    }
}

#[test]
fn html_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let page = "<h1>Report</h1>\n<p>Hello world</p>\n<p><a href=\"https://example.com/x\">Read more</a></p>";

        // NULL and UTF-8 errors. NULL with a zero length is an empty page.
        assert_eq!(pdfgen_doc_add_html(ptr::null_mut(), page.as_ptr(), page.len(), 0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_html(doc, ptr::null(), 5, 0), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_add_html(doc, ptr::null(), 0, 0), PDFGEN_OK, "{}", last_error());
        let invalid = b"<p>ok</p><p>\xff\xfe</p>";
        assert_eq!(pdfgen_doc_add_html(doc, invalid.as_ptr(), invalid.len(), 0), PDFGEN_ERR_UTF8);
        let truncated = &"<p>caf\u{e9}</p>".as_bytes()[..7];
        assert_eq!(pdfgen_doc_add_html(doc, truncated.as_ptr(), truncated.len(), 0), PDFGEN_ERR_UTF8, "a cut-off multi-byte character");
        // Unknown flag bits, however they are combined with a known one.
        for flags in [2, -1, 1 << 20, PDFGEN_HTML_BOOKMARKS | 2, i32::MIN] {
            assert_eq!(add_html(doc, page, flags), PDFGEN_ERR_ARG, "{flags}");
        }

        // None of that added a block, so the document renders as an empty one does.
        let empty = render(pdfgen_doc_new());
        assert_eq!(render(doc), empty);

        // A page: text, a link; the bookmarks flag adds an outline and nothing else changes it.
        assert_eq!(add_html(doc, page, 0), PDFGEN_OK, "{}", last_error());
        let plain = render(doc);
        let text = qdf_text("ffi_html", &plain);
        assert!(text.contains("(Report) Tj") && text.contains("(Hello world) Tj") && text.contains("(Read more) Tj"), "{text}");
        assert!(text.contains("/URI (https://example.com/x)"), "{text}");
        assert!(!text.contains("/Outlines"));
        let marked = pdfgen_doc_new();
        assert_eq!(add_html(marked, page, PDFGEN_HTML_BOOKMARKS), PDFGEN_OK, "{}", last_error());
        let text = qdf_text("ffi_html_bookmarks", &render(marked));
        assert!(text.contains("/Outlines") && text.contains("/Title (Report)"), "{text}");
        pdfgen_doc_free(marked);

        // A second page appends after the first one.
        assert_eq!(add_html(doc, "<p>Second</p>", 0), PDFGEN_OK);
        let text = qdf_text("ffi_html_two", &render(doc));
        assert!(text.find("(Report) Tj").unwrap() < text.find("(Second) Tj").unwrap());

        pdfgen_doc_free(doc);
    }
}

#[test]
fn html_errors_carry_the_line_and_leave_the_document_unchanged() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("Existing").as_ptr(), 0, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_link_last(doc, PDFGEN_LINK_URI, cs("https://example.com").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_html(doc, b"<p>kept</p>".as_ptr(), 11, 0), PDFGEN_OK);
        let before = render(doc);

        // The error is in the last element, after a heading, a link, a title and a language were converted.
        let pages = [
            ("<html lang=\"fr\"><head><title>New</title></head><body>\n<h1>Title</h1>\n<p><a href=\"https://example.org\">l</a></p>\n<p style=\"float: left\">x</p></body></html>", "line 4", "float"),
            ("<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>", "line 3", "script"),
            ("<h1>Title</h1>\n<p>x <b>y</b> z</p>", "line 2", "split"),
            ("<p>ok</p>\n<p>&bogus;</p>", "line 2", "bogus"),
            ("<p>ok</p>\n\n<img src=\"http://example.com/a.jpg\" alt=\"a\">", "line 3", "http"),
            ("<p>ok</p>\n<p>unclosed", "line 2", "p"),
        ];
        for (page, line, what) in pages {
            assert_eq!(add_html(doc, page, PDFGEN_HTML_BOOKMARKS), PDFGEN_ERR_CORE, "{page}");
            let m = last_error();
            assert!(m.contains("bad html") && m.contains(line) && m.contains(what), "{page}: {m}");
            assert_eq!(render(doc), before, "{page}");
        }

        // A bad argument is refused before the page is read, with the same result.
        assert_eq!(add_html(doc, "<p>fine</p>", 4), PDFGEN_ERR_ARG);
        assert_eq!(render(doc), before);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn html_input_is_limited_to_16_mib() {
    const LIMIT: usize = 16 * 1024 * 1024;
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("Existing").as_ptr(), 0, 12.0), PDFGEN_OK);
        let before = render(doc);

        let at_limit = format!("<p>{}</p>", "a".repeat(LIMIT - 7));
        assert_eq!(at_limit.len(), LIMIT);
        let big = pdfgen_doc_new();
        assert_eq!(add_html(big, &at_limit, 0), PDFGEN_OK, "{}", last_error());
        pdfgen_doc_free(big);

        let over = format!("<p>{}</p>", "a".repeat(LIMIT - 6));
        assert_eq!(add_html(doc, &over, 0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("bad html") && last_error().contains("limit"), "{}", last_error());
        assert_eq!(render(doc), before);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn name_font_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let other = pdfgen_doc_new();
        let (mut regular, mut bold, mut foreign) = (0, 0, 0);
        for out in [&mut regular, &mut bold] {
            assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), out), PDFGEN_OK);
        }
        assert_eq!(pdfgen_doc_add_font(other, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut foreign), PDFGEN_OK);

        // NULL and UTF-8 errors.
        let invalid = [0xffu8, 0];
        assert_eq!(pdfgen_doc_name_font(ptr::null_mut(), cs("Test").as_ptr(), regular), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_name_font(doc, ptr::null(), regular), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_name_font(doc, invalid.as_ptr().cast(), regular), PDFGEN_ERR_UTF8);

        // Arguments the core refuses: a built-in or unknown font code, another document's font, a bad name.
        for code in [0, 3, 11, -1, regular.max(bold) + 1_000_000, foreign] {
            assert_eq!(pdfgen_doc_name_font(doc, cs("Test").as_ptr(), code), PDFGEN_ERR_ARG, "code {code}");
        }
        for name in ["", "a,b", "a\"b", "a\u{1}b", &"x".repeat(65)] {
            assert_eq!(pdfgen_doc_name_font(doc, cs(name).as_ptr(), regular), PDFGEN_ERR_ARG, "{name:?}");
            assert!(last_error().contains("bad font"), "{}", last_error());
        }

        // Names are taken once, whatever the case or the spacing; a refusal changes nothing.
        assert_eq!(pdfgen_doc_name_font(doc, cs("Test").as_ptr(), regular), PDFGEN_OK, "{}", last_error());
        for name in ["Test", "test", " TEST "] {
            assert_eq!(pdfgen_doc_name_font(doc, cs(name).as_ptr(), bold), PDFGEN_ERR_ARG, "{name:?}");
            assert!(last_error().contains("bad font"), "{}", last_error());
        }
        assert_eq!(pdfgen_doc_name_font(doc, cs("Test Bold").as_ptr(), bold), PDFGEN_OK, "{}", last_error());

        // The names reach font-family; an unknown family fails with the line, and the page is not added.
        assert_eq!(add_html(doc, "<p style=\"font-family: Test\">ABC</p>\n<p style=\"font-family: Test Bold\">ABC</p>", 0), PDFGEN_OK, "{}", last_error());
        let bytes = render(doc);
        let text = qdf_text("ffi_named_font", &bytes);
        assert!(text.contains("/Type0"), "the named font is embedded");
        assert_eq!(add_html(doc, "<p>ok</p>\n<p style=\"font-family: Nowhere\">x</p>", 0), PDFGEN_ERR_CORE);
        assert!(last_error().contains("line 2") && last_error().contains("Nowhere"), "{}", last_error());
        assert_eq!(render(doc), bytes);

        // A name is per document: `other` has not named its font, so the same family fails there.
        assert_eq!(add_html(other, "<p style=\"font-family: Test\">ABC</p>", 0), PDFGEN_ERR_CORE);

        pdfgen_doc_free(doc);
        pdfgen_doc_free(other);
    }
}

/// A length no slice or array can have is refused before anything is read. The pointers are valid but short, so a
/// length used as it came would read far out of bounds, and `slice::from_raw_parts` forbids one above `isize::MAX`.
#[test]
fn lengths_no_array_can_have_are_refused_before_any_read() {
    unsafe {
        let doc = pdfgen_doc_new();
        let before = render(doc);
        let bytes = [0u8; 4];
        let one: *const c_char = cs("a").into_raw();
        let cells = [one];
        let mut font = 0i32;
        for len in [usize::MAX, isize::MAX as usize + 1] {
            assert_eq!(pdfgen_doc_add_font(doc, bytes.as_ptr(), len, &mut font), PDFGEN_ERR_ARG, "add_font {len}");
            assert_eq!(font, -1, "the output font is cleared");
            assert_eq!(pdfgen_doc_add_image_jpeg(doc, bytes.as_ptr(), len, 50.0), PDFGEN_ERR_ARG, "jpeg {len}");
            assert_eq!(pdfgen_doc_add_image_png(doc, bytes.as_ptr(), len, 50.0), PDFGEN_ERR_ARG, "png {len}");
            assert_eq!(pdfgen_doc_add_image_raw(doc, 1, 1, 3, bytes.as_ptr(), len, 50.0), PDFGEN_ERR_ARG, "raw {len}");
            assert_eq!(pdfgen_doc_add_svg(doc, bytes.as_ptr(), len, 50.0), PDFGEN_ERR_ARG, "svg {len}");
            assert_eq!(pdfgen_doc_add_html(doc, bytes.as_ptr(), len, 0), PDFGEN_ERR_ARG, "html {len}");
            assert!(last_error().contains("larger than isize::MAX"), "{}", last_error());
        }
        // A count of cells: the widths, a header, a row and the options of a drop-down.
        let widths = [10.0f32];
        assert!(pdfgen_table_new(widths.as_ptr(), usize::MAX, 10.0).is_null());
        let t = pdfgen_table_new(widths.as_ptr(), 1, 10.0);
        assert_eq!(pdfgen_table_set_header(t, cells.as_ptr(), 1), PDFGEN_OK);
        for n in [usize::MAX, isize::MAX as usize / std::mem::size_of::<*const c_char>() + 1] {
            assert_eq!(pdfgen_table_set_header(t, cells.as_ptr(), n), PDFGEN_ERR_ARG, "header {n}");
            assert_eq!(pdfgen_table_add_row(t, cells.as_ptr(), n), PDFGEN_ERR_ARG, "row {n}");
            assert!(last_error().contains("cell count"), "{}", last_error());
            assert_eq!(pdfgen_doc_add_dropdown(doc, cs("d").as_ptr(), cells.as_ptr(), n, -1, 100.0, 20.0, 0, ptr::null()), PDFGEN_ERR_ARG, "options {n}");
        }
        // The refusals changed neither the document nor the table: the header it had is still its header and it has no
        // row, so it renders as a table made only of that header.
        assert_eq!(render(doc), before, "a refused call changed the document");
        assert_eq!(pdfgen_doc_add_table(doc, t), PDFGEN_OK);
        let got = render(doc);
        assert_ne!(got, before, "the table with its header was not added");
        let reference_table = pdfgen_table_new(widths.as_ptr(), 1, 10.0);
        assert_eq!(pdfgen_table_set_header(reference_table, cells.as_ptr(), 1), PDFGEN_OK);
        let reference = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_table(reference, reference_table), PDFGEN_OK);
        assert_eq!(got, render(reference), "a refused header or row changed the table");
        drop(CString::from_raw(one as *mut c_char));
        pdfgen_table_free(t);
        pdfgen_table_free(reference_table);
        pdfgen_doc_free(doc);
        pdfgen_doc_free(reference);
    }
}

// ---------------------------------------------------------------------------------------------------------
// Encryption
// ---------------------------------------------------------------------------------------------------------

/// `qpdf` with `args` on the file `name` holding `bytes`.
fn qpdf_on(name: &str, bytes: &[u8], args: &[&str]) -> std::process::Output {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&p, bytes).unwrap();
    Command::new("qpdf").args(args).arg(p.to_str().unwrap()).output().expect("qpdf installed")
}

/// Whether `qpdf --check --password=<password>` finds nothing wrong: the password opens the file.
fn opens(name: &str, bytes: &[u8], password: Option<&str>) -> bool {
    let pw = password.map(|p| format!("--password={p}"));
    let mut args = vec!["--check"];
    args.extend(pw.as_deref());
    qpdf_on(name, bytes, &args).status.success()
}

/// What `qpdf --show-encryption` prints with `password`.
fn encryption_of(name: &str, bytes: &[u8], password: &str) -> String {
    let pw = format!("--password={password}");
    let o = qpdf_on(name, bytes, &["--show-encryption", &pw]);
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// The QDF text of `bytes` (decrypted with `password` if given), without the `/ID` and `/Encrypt` lines that differ by
/// design.
fn qdf_without_ids(name: &str, bytes: &[u8], password: Option<&str>) -> String {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.qdf"));
    let pw = password.map(|p| format!("--password={p}"));
    let mut args = vec!["--qdf", "--object-streams=disable"];
    if let Some(pw) = &pw {
        args.extend(["--decrypt", pw.as_str()]);
    }
    let input = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&input, bytes).unwrap();
    args.extend([input.to_str().unwrap(), out.to_str().unwrap()]);
    let o = Command::new("qpdf").args(&args).output().expect("qpdf installed");
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&std::fs::read(&out).unwrap())
        .lines()
        .filter(|l| !l.trim_start().starts_with("/ID ") && !l.trim_start().starts_with("/Encrypt "))
        .collect::<Vec<_>>()
        .join("\n")
}

unsafe fn set_encryption(doc: *mut PdfgenDoc, level: i32, user: Option<&str>, owner: Option<&str>, permissions: i32) -> i32 {
    let (user, owner) = (user.map(cs), owner.map(cs));
    let ptr_of = |c: &Option<CString>| c.as_ref().map_or(ptr::null(), |c| c.as_ptr());
    pdfgen_doc_set_encryption(doc, level, ptr_of(&user), ptr_of(&owner), permissions)
}

#[test]
fn encryption_through_the_c_abi() {
    unsafe {
        // The values the wrappers copy.
        assert_eq!([PDFGEN_ENCRYPT_OFF, PDFGEN_ENCRYPT_AES256], [0, 1]);
        let flags = [
            PDFGEN_PERM_PRINT,
            PDFGEN_PERM_MODIFY,
            PDFGEN_PERM_COPY,
            PDFGEN_PERM_ANNOTATE,
            PDFGEN_PERM_FILL_FORMS,
            PDFGEN_PERM_ACCESSIBILITY,
            PDFGEN_PERM_ASSEMBLE,
            PDFGEN_PERM_PRINT_HQ,
        ];
        assert_eq!(flags, [1, 2, 4, 8, 16, 32, 64, 128]);
        assert_eq!(PDFGEN_PERM_ALL, 255);

        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_text(doc, cs("Confidential (draft) \\ report").as_ptr(), 1, 16.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("A (secret) title").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_CREATED, cs("2026-12-11T09:30:00Z").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_bookmark(doc, cs("Chapter (1)").as_ptr(), 1), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("second").as_ptr(), 0, 11.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_annotate_last(doc, PDFGEN_ANNOT_NOTE, cs("a (note)").as_ptr()), PDFGEN_OK);
        let plain = render(doc);
        assert!(!contains(&plain, "/Encrypt"));
        let plain_qdf = qdf_without_ids("ffi_enc_plain.pdf", &plain, None);

        // A user and an owner password, with two permissions.
        let perms = PDFGEN_PERM_PRINT | PDFGEN_PERM_ACCESSIBILITY;
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("user pw"), Some("owner pw"), perms), PDFGEN_OK, "{}", last_error());
        let (first, second) = (render(doc), render(doc));
        assert_ne!(first, second, "every render draws new randomness");
        for bytes in [&first, &second] {
            assert!(!contains(bytes, "Confidential") && !contains(bytes, "secret"));
            assert!(opens("ffi_enc.pdf", bytes, Some("user pw")) && opens("ffi_enc.pdf", bytes, Some("owner pw")));
            for wrong in [None, Some("wrong"), Some("user"), Some("owner pw ")] {
                assert!(!opens("ffi_enc.pdf", bytes, wrong), "{wrong:?} opened the file");
            }
            assert_eq!(qdf_without_ids("ffi_enc.pdf", bytes, Some("owner pw")), plain_qdf, "the decrypted file is not the plain one");
        }
        let shown = encryption_of("ffi_enc.pdf", &first, "user pw");
        for want in [
            "R = 6",
            "stream encryption method: AESv3",
            "string encryption method: AESv3",
            "print low resolution: allowed",
            "extract for accessibility: allowed",
            "print high resolution: not allowed",
            "extract for any purpose: not allowed",
            "modify other: not allowed",
            "modify annotations: not allowed",
            "modify forms: not allowed",
            "modify document assembly: not allowed",
        ] {
            assert!(shown.contains(want), "no {want:?} in {shown}");
        }

        // NULL user password: the empty password, which opens the file for anyone; the restrictions still apply.
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, None, Some("owner pw"), PDFGEN_PERM_PRINT), PDFGEN_OK, "{}", last_error());
        let anyone = render(doc);
        assert!(opens("ffi_enc_anyone.pdf", &anyone, None) && opens("ffi_enc_anyone.pdf", &anyone, Some("owner pw")));
        assert!(!opens("ffi_enc_anyone.pdf", &anyone, Some("wrong")));
        assert!(encryption_of("ffi_enc_anyone.pdf", &anyone, "").contains("extract for any purpose: not allowed"));

        // NULL owner password: the same as the user password.
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("same pw"), None, PDFGEN_PERM_ALL), PDFGEN_OK, "{}", last_error());
        let same = render(doc);
        assert!(opens("ffi_enc_same.pdf", &same, Some("same pw")) && !opens("ffi_enc_same.pdf", &same, None));
        assert!(encryption_of("ffi_enc_same.pdf", &same, "same pw").contains("P = -4"));
        // The document now holds `same pw`, ALL. Whatever fails below leaves it so.
        let still_same = |what: &str| {
            let again = render(doc);
            assert!(opens("ffi_enc_still.pdf", &again, Some("same pw")), "{what}: the settings changed");
            assert!(encryption_of("ffi_enc_still.pdf", &again, "same pw").contains("P = -4"), "{what}: the permissions changed");
        };

        // NULL doc, whatever else is passed.
        for level in [PDFGEN_ENCRYPT_OFF, PDFGEN_ENCRYPT_AES256, 7] {
            assert_eq!(set_encryption(ptr::null_mut(), level, Some("u"), Some("o"), PDFGEN_PERM_ALL), PDFGEN_ERR_NULL, "level {level}");
            assert_eq!(set_encryption(ptr::null_mut(), level, None, None, 0), PDFGEN_ERR_NULL, "level {level}");
        }

        // A password that is not UTF-8.
        let invalid = [0xffu8, 0xfe, 0];
        let ok_pw = cs("fine");
        assert_eq!(pdfgen_doc_set_encryption(doc, PDFGEN_ENCRYPT_AES256, invalid.as_ptr().cast(), ok_pw.as_ptr(), PDFGEN_PERM_ALL), PDFGEN_ERR_UTF8);
        assert_eq!(pdfgen_doc_set_encryption(doc, PDFGEN_ENCRYPT_AES256, ok_pw.as_ptr(), invalid.as_ptr().cast(), PDFGEN_PERM_ALL), PDFGEN_ERR_UTF8);
        assert!(last_error().contains("UTF-8"), "{}", last_error());
        still_same("invalid UTF-8");

        // An unknown level, and permissions that are not a sum of the flags.
        for level in [2, -1, 99, i32::MIN, i32::MAX] {
            assert_eq!(set_encryption(doc, level, Some("u"), Some("o"), PDFGEN_PERM_ALL), PDFGEN_ERR_ARG, "level {level}");
            assert!(last_error().contains("encryption level"), "{}", last_error());
        }
        for permissions in [256, 511, 1000, -1, i32::MIN, i32::MAX] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("u"), Some("o"), permissions), PDFGEN_ERR_ARG, "permissions {permissions}");
            assert!(last_error().contains("0 to 255"), "{}", last_error());
        }
        still_same("a bad level or permissions");

        // Passwords: 127 bytes at most (bytes, not characters).
        let (long, wide) = ("a".repeat(128), "\u{e9}".repeat(64));
        for (user, owner) in [(Some(long.as_str()), Some("o")), (Some("u"), Some(long.as_str())), (Some(wide.as_str()), None), (None, Some(wide.as_str()))] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, user, owner, PDFGEN_PERM_ALL), PDFGEN_ERR_ARG, "{user:?} {owner:?}");
            assert!(last_error().contains("128 bytes"), "{}", last_error());
        }
        still_same("a password over 127 bytes");
        let (max_user, max_owner) = ("a".repeat(127), format!("{}a", "\u{e9}".repeat(63)));
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some(&max_user), Some(&max_owner), PDFGEN_PERM_PRINT), PDFGEN_OK, "{}", last_error());
        let longest = render(doc);
        assert!(opens("ffi_enc_longest.pdf", &longest, Some(&max_user)) && opens("ffi_enc_longest.pdf", &longest, Some(&max_owner)));
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("same pw"), None, PDFGEN_PERM_ALL), PDFGEN_OK);

        // What the core refuses. (a) An empty user password with nothing withheld: anyone could open the file with
        // every right. The accessibility flag is always granted, so ALL without it is nothing withheld too.
        let not_acc = PDFGEN_PERM_ALL & !PDFGEN_PERM_ACCESSIBILITY;
        for (user, owner, permissions) in [
            (None, None, PDFGEN_PERM_ALL),
            (Some(""), Some(""), PDFGEN_PERM_ALL),
            (None, Some("o"), PDFGEN_PERM_ALL),
            (Some(""), Some("o"), not_acc),
            (None, None, not_acc),
        ] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, user, owner, permissions), PDFGEN_ERR_CORE, "{user:?} {owner:?} {permissions}");
            let e = last_error();
            assert!(e.contains("user password is empty") && e.contains("not restricted") && e.contains("protect nothing"), "{e}");
        }
        still_same("an empty user password with every right");

        // (b) Restrictions with the user as the owner: the owner NULL, empty or equal to the user, or both empty.
        for permissions in [0, PDFGEN_PERM_PRINT, 254, PDFGEN_PERM_ACCESSIBILITY] {
            for (user, owner, why) in [
                (Some("u"), None, "empty, so it is the user password"),
                (Some("u"), Some(""), "empty, so it is the user password"),
                (Some("same pw"), Some("same pw"), "the same as the user password"),
                (None, None, "empty, so it is the user password"),
                (Some(""), Some(""), "empty, so it is the user password"),
            ] {
                assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, user, owner, permissions), PDFGEN_ERR_CORE, "{user:?} {owner:?} {permissions}");
                let e = last_error();
                assert!(e.contains("restricted") && e.contains(why) && e.contains("bind nobody"), "{e}");
            }
        }
        still_same("restrictions with the user as the owner");

        // (c) A control character (C0, DEL, C1) in either password. NUL cannot be passed: it ends the string.
        for (user, owner) in [(Some("sw0rdfish\u{1}"), Some("o")), (Some("u"), Some("\u{7f}sw0rdfish")), (Some("u"), Some("o\u{85}")), (Some("a\nb"), None)] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, user, owner, PDFGEN_PERM_ALL), PDFGEN_ERR_CORE, "{user:?} {owner:?}");
            let e = last_error();
            assert!(e.contains("control character") && e.contains("SASLprep") && !e.contains("sw0rdfish"), "{e}");
        }
        still_same("a control character");

        // Accepted: nothing withheld with a user password alone (or an equal owner), and restricted with an empty
        // user password and a different owner (a permissions-only file).
        for (user, owner, permissions) in [(Some("u"), None, not_acc), (Some("u"), Some("u"), PDFGEN_PERM_ALL), (None, Some("o"), 0), (None, Some("o"), PDFGEN_PERM_PRINT)] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, user, owner, permissions), PDFGEN_OK, "{user:?} {owner:?} {permissions}: {}", last_error());
        }
        // Every sum of the flags is accepted when there is an owner password.
        for permissions in 0..=PDFGEN_PERM_ALL {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("u"), Some("o"), permissions), PDFGEN_OK, "permissions {permissions}");
        }
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("same pw"), None, PDFGEN_PERM_ALL), PDFGEN_OK);

        // A string ends at its first NUL, as everywhere in this ABI: a password cannot hold one.
        let with_nul = b"ab\0cd\0";
        assert_eq!(pdfgen_doc_set_encryption(doc, PDFGEN_ENCRYPT_AES256, with_nul.as_ptr().cast(), ptr::null(), PDFGEN_PERM_ALL), PDFGEN_OK);
        let cut = render(doc);
        assert!(opens("ffi_enc_nul.pdf", &cut, Some("ab")) && !opens("ffi_enc_nul.pdf", &cut, Some("abcd")));

        // OFF clears the encryption and reads nothing else: garbage in the other arguments is fine. The file is
        // then the plain one, byte for byte.
        assert_eq!(pdfgen_doc_set_encryption(doc, PDFGEN_ENCRYPT_OFF, invalid.as_ptr().cast(), invalid.as_ptr().cast(), 99_999), PDFGEN_OK);
        assert_eq!(render(doc), plain);
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_OFF, None, None, -1), PDFGEN_OK);
        // With no encryption set, failures leave it off.
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, None, None, PDFGEN_PERM_ALL), PDFGEN_ERR_CORE);
        assert_eq!(set_encryption(doc, 5, Some("u"), None, PDFGEN_PERM_ALL), PDFGEN_ERR_ARG);
        assert_eq!(render(doc), plain);
        pdfgen_doc_free(doc);
    }
}

/// PDF/A forbids encryption: `pdfgen_doc_set_encryption` takes the settings and `pdfgen_doc_render` fails with the
/// core's message. PDF/UA renders encrypted with any permissions.
#[test]
fn encryption_with_pdfa_and_pdfua_through_the_c_abi() {
    unsafe {
        let doc = pdfgen_doc_new();
        let mut font = -1;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("ABC DEA").as_ptr(), font, 12.0), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfa(doc, PDFGEN_PDFA_4), PDFGEN_OK);
        let plain = render(doc);
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("u"), Some("o"), PDFGEN_PERM_ALL), PDFGEN_OK, "{}", last_error());
        let (mut data, mut len) = (0xdead as *mut u8, 7usize);
        assert_eq!(pdfgen_doc_render(doc, &mut data, &mut len), PDFGEN_ERR_CORE);
        assert!(data.is_null() && len == 0);
        let e = last_error();
        assert!(e.contains("bad pdfa") && e.contains("encrypted") && e.contains("PDF/A forbids"), "{e}");
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_OFF, None, None, 0), PDFGEN_OK);
        assert_eq!(render(doc), plain);
        pdfgen_doc_free(doc);

        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, cs("ABC report").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_LANGUAGE, cs("en-GB").as_ptr()), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfua(doc, PDFGEN_PDFUA_2), PDFGEN_OK);
        assert_eq!(pdfgen_doc_add_text(doc, cs("ABC DEA").as_ptr(), font, 12.0), PDFGEN_OK);
        let plain = render(doc);
        // PDF/UA is fine with any permissions: bit 10 is always granted, so assistive technology can read the file.
        for permissions in [0, PDFGEN_PERM_ACCESSIBILITY, PDFGEN_PERM_ALL & !PDFGEN_PERM_ACCESSIBILITY, PDFGEN_PERM_PRINT | PDFGEN_PERM_COPY, PDFGEN_PERM_ALL] {
            assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("u"), Some("o"), permissions), PDFGEN_OK, "{}", last_error());
            let enc = render(doc);
            assert!(opens("ffi_enc_ua.pdf", &enc, Some("u")), "permissions {permissions}");
            assert!(encryption_of("ffi_enc_ua.pdf", &enc, "u").contains("extract for accessibility: allowed"), "permissions {permissions}");
            assert_eq!(qdf_without_ids("ffi_enc_ua.pdf", &enc, Some("o")), qdf_without_ids("ffi_enc_ua_plain.pdf", &plain, None), "permissions {permissions}");
        }
        pdfgen_doc_free(doc);
    }
}

// ---------------------------------------------------------------------------------------------------------
// Readers (`pdfgen_doc_get_*`, `pdfgen_doc_font_name`) and `pdfgen_doc_text_width`, called as a wrapper does.

type TextReader = unsafe extern "C" fn(*const PdfgenDoc, i32, *mut *mut u8, *mut usize) -> i32;

/// What a wrapper does with a text reader: `None` for "not set" (NULL and 0), else the string, after checking the
/// buffer is the text and one NUL, and releasing it with `pdfgen_buffer_free(data, len)`.
unsafe fn read_text(f: TextReader, doc: *const PdfgenDoc, id: i32) -> Option<String> {
    let (mut data, mut len) = (ptr::null_mut(), 0usize);
    assert_eq!(f(doc, id, &mut data, &mut len), PDFGEN_OK, "{}", last_error());
    if data.is_null() {
        assert_eq!(len, 0, "an unset value is NULL and 0");
        return None;
    }
    assert!(len >= 2, "a set value is never empty");
    let bytes = std::slice::from_raw_parts(data, len);
    assert_eq!(bytes[len - 1], 0, "the buffer ends with a NUL");
    let s = CStr::from_ptr(data.cast()).to_str().unwrap().to_owned();
    assert_eq!(s.len(), len - 1, "the NUL counts in the length and is the only one");
    pdfgen_buffer_free(data, len);
    Some(s)
}

unsafe fn meta(doc: *const PdfgenDoc, field: i32) -> Option<String> {
    read_text(pdfgen_doc_get_metadata, doc, field)
}

unsafe fn set_meta(doc: *mut PdfgenDoc, field: i32, v: &str) {
    assert_eq!(pdfgen_doc_set_metadata(doc, field, cs(v).as_ptr()), PDFGEN_OK, "{}", last_error());
}

unsafe fn width(doc: *const PdfgenDoc, text: &str, font: i32, size: f32) -> f32 {
    let mut w = -1.0f32;
    assert_eq!(pdfgen_doc_text_width(doc, cs(text).as_ptr(), font, size, &mut w), PDFGEN_OK, "{}", last_error());
    w
}

#[test]
fn a_new_document_reads_back_its_defaults_and_every_optional_value_is_unset() {
    unsafe {
        let doc = pdfgen_doc_new();
        let mut f = [-1.0f32; 6];
        assert_eq!(
            pdfgen_doc_get_page(doc, &mut f[0], &mut f[1], &mut f[2], &mut f[3], &mut f[4], &mut f[5]),
            PDFGEN_OK
        );
        assert_eq!(f, [595.0, 842.0, 50.0, 50.0, 50.0, 50.0]);
        for field in PDFGEN_META_TITLE..=PDFGEN_META_MODIFIED {
            assert_eq!(meta(doc, field), None, "metadata field {field}");
        }
        for slot in PDFGEN_SLOT_HEADER_LEFT..=PDFGEN_SLOT_FOOTER_RIGHT {
            assert_eq!(read_text(pdfgen_doc_get_page_text, doc, slot), None, "slot {slot}");
        }
        for band in [PDFGEN_BAND_HEADER, PDFGEN_BAND_FOOTER] {
            let (mut font, mut size) = (-1, -1.0f32);
            assert_eq!(pdfgen_doc_get_page_band_style(doc, band, &mut font, &mut size), PDFGEN_OK);
            assert_eq!((font, size), (0, 9.0), "Helvetica, 9 pt");
        }
        let (mut first, mut skip) = (99u32, -1);
        assert_eq!(pdfgen_doc_get_page_numbering(doc, &mut first, &mut skip), PDFGEN_OK);
        assert_eq!((first, skip), (1, 0));
        let (mut a, mut u, mut e, mut p) = (-1, -1, -1, -1);
        assert_eq!(pdfgen_doc_get_pdfa(doc, &mut a), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_pdfua(doc, &mut u), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_encryption(doc, &mut e, &mut p), PDFGEN_OK);
        assert_eq!((a, u, e, p), (PDFGEN_PDFA_OFF, PDFGEN_PDFUA_OFF, PDFGEN_ENCRYPT_OFF, 0));
        pdfgen_doc_free(doc);
    }
}

#[test]
fn the_page_reads_back_what_was_set_and_a_rejected_page_changes_nothing() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_page(doc, 612.0, 792.0, 72.0, 36.0, 54.0, 18.5), PDFGEN_OK);
        let mut f = [-1.0f32; 6];
        let read = |f: &mut [f32; 6]| {
            pdfgen_doc_get_page(doc, &mut f[0], &mut f[1], &mut f[2], &mut f[3], &mut f[4], &mut f[5])
        };
        assert_eq!(read(&mut f), PDFGEN_OK);
        assert_eq!(f, [612.0, 792.0, 72.0, 36.0, 54.0, 18.5]);
        assert_eq!(pdfgen_doc_set_page(doc, 10.0, 792.0, 0.0, 0.0, 0.0, 0.0), PDFGEN_ERR_ARG);
        assert_eq!(read(&mut f), PDFGEN_OK);
        assert_eq!(f, [612.0, 792.0, 72.0, 36.0, 54.0, 18.5]);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn metadata_round_trips_utf8_and_clearing_makes_it_unset_again() {
    unsafe {
        let doc = pdfgen_doc_new();
        let title = "Zażółć gęślą jaźń – 日本語 \u{1F600}";
        set_meta(doc, PDFGEN_META_TITLE, title);
        set_meta(doc, PDFGEN_META_AUTHOR, "Renée\nO'Brien");
        set_meta(doc, PDFGEN_META_LANGUAGE, "en-GB");
        set_meta(doc, PDFGEN_META_CREATED, "2026-11-29T14:45:26+08:00");
        set_meta(doc, PDFGEN_META_MODIFIED, "2026-11-29T06:45:26+00:00");
        assert_eq!(meta(doc, PDFGEN_META_TITLE).as_deref(), Some(title));
        assert_eq!(meta(doc, PDFGEN_META_AUTHOR).as_deref(), Some("Renée\nO'Brien"));
        assert_eq!(meta(doc, PDFGEN_META_LANGUAGE).as_deref(), Some("en-GB"));
        assert_eq!(meta(doc, PDFGEN_META_CREATED).as_deref(), Some("2026-11-29T14:45:26+08:00"));
        assert_eq!(meta(doc, PDFGEN_META_MODIFIED).as_deref(), Some("2026-11-29T06:45:26Z"), "+00:00 is written Z");
        // The other fields are still unset: one field does not leak into another.
        for field in [PDFGEN_META_SUBJECT, PDFGEN_META_KEYWORDS, PDFGEN_META_CREATOR, PDFGEN_META_PRODUCER] {
            assert_eq!(meta(doc, field), None, "field {field}");
        }
        // A negative offset and a date read back are accepted by the setter again.
        set_meta(doc, PDFGEN_META_CREATED, "2026-01-02T03:04:05-05:30");
        let created = meta(doc, PDFGEN_META_CREATED).unwrap();
        assert_eq!(created, "2026-01-02T03:04:05-05:30");
        set_meta(doc, PDFGEN_META_MODIFIED, &created);

        // NULL and "" clear, and a rejected value keeps the old one.
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_TITLE, ptr::null()), PDFGEN_OK);
        assert_eq!(meta(doc, PDFGEN_META_TITLE), None);
        set_meta(doc, PDFGEN_META_AUTHOR, "");
        assert_eq!(meta(doc, PDFGEN_META_AUTHOR), None);
        assert_eq!(pdfgen_doc_set_metadata(doc, PDFGEN_META_LANGUAGE, cs("not a tag").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(meta(doc, PDFGEN_META_LANGUAGE).as_deref(), Some("en-GB"));
        pdfgen_doc_free(doc);
    }
}

#[test]
fn readers_reject_null_and_bad_ids_and_leave_the_out_params_alone() {
    unsafe {
        let doc = pdfgen_doc_new();
        set_meta(doc, PDFGEN_META_TITLE, "t");
        let sentinel = 0xdead as *mut u8;
        let readers: [(&str, TextReader, i32, i32); 2] = [
            ("metadata", pdfgen_doc_get_metadata, PDFGEN_META_TITLE, PDFGEN_META_MODIFIED + 1),
            ("page text", pdfgen_doc_get_page_text, PDFGEN_SLOT_HEADER_LEFT, PDFGEN_SLOT_FOOTER_RIGHT + 1),
        ];
        for (name, f, good, bad) in readers {
            let (mut d, mut l) = (sentinel, 7usize);
            assert_eq!(f(ptr::null(), good, &mut d, &mut l), PDFGEN_ERR_NULL, "{name}");
            assert_eq!(f(doc, good, ptr::null_mut(), &mut l), PDFGEN_ERR_NULL, "{name}");
            assert_eq!(f(doc, good, &mut d, ptr::null_mut()), PDFGEN_ERR_NULL, "{name}");
            for id in [bad, -1, i32::MIN, i32::MAX] {
                assert_eq!(f(doc, id, &mut d, &mut l), PDFGEN_ERR_ARG, "{name} id {id}");
            }
            assert!(d == sentinel && l == 7, "{name}: an error writes nothing");
        }

        // Font name and text width: the same rules.
        let (mut d, mut l) = (sentinel, 7usize);
        assert_eq!(pdfgen_doc_font_name(ptr::null(), 0, &mut d, &mut l), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_font_name(doc, 0, ptr::null_mut(), &mut l), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_font_name(doc, 0, &mut d, ptr::null_mut()), PDFGEN_ERR_NULL);
        for code in [99, -1, 1_000_000] {
            assert_eq!(pdfgen_doc_font_name(doc, code, &mut d, &mut l), PDFGEN_ERR_ARG, "code {code}");
        }
        assert!(d == sentinel && l == 7);

        // The scalar readers.
        let (mut f, mut i) = (-5.0f32, -5i32);
        assert_eq!(pdfgen_doc_get_page_band_style(ptr::null(), 0, &mut i, &mut f), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_page_band_style(doc, 0, ptr::null_mut(), &mut f), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_page_band_style(doc, 0, &mut i, ptr::null_mut()), PDFGEN_ERR_NULL);
        for band in [2, -1] {
            assert_eq!(pdfgen_doc_get_page_band_style(doc, band, &mut i, &mut f), PDFGEN_ERR_ARG);
        }
        let mut u = 5u32;
        assert_eq!(pdfgen_doc_get_page_numbering(ptr::null(), &mut u, &mut i), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_page_numbering(doc, ptr::null_mut(), &mut i), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_page_numbering(doc, &mut u, ptr::null_mut()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_pdfa(ptr::null(), &mut i), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_pdfa(doc, ptr::null_mut()), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_pdfua(ptr::null(), &mut i), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_pdfua(doc, ptr::null_mut()), PDFGEN_ERR_NULL);
        let mut p = -5;
        assert_eq!(pdfgen_doc_get_encryption(ptr::null(), &mut i, &mut p), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_encryption(doc, ptr::null_mut(), &mut p), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_get_encryption(doc, &mut i, ptr::null_mut()), PDFGEN_ERR_NULL);
        let mut g = [-5.0f32; 6];
        let gp = g.as_mut_ptr();
        for hole in 0..6 {
            let mut args = [gp, gp.add(1), gp.add(2), gp.add(3), gp.add(4), gp.add(5)];
            args[hole] = ptr::null_mut();
            assert_eq!(
                pdfgen_doc_get_page(doc, args[0], args[1], args[2], args[3], args[4], args[5]),
                PDFGEN_ERR_NULL,
                "out pointer {hole}"
            );
        }
        assert_eq!(pdfgen_doc_get_page(ptr::null(), gp, gp, gp, gp, gp, gp), PDFGEN_ERR_NULL);
        assert_eq!((f, i, p, u, g), (-5.0, -5, -5, 5, [-5.0; 6]), "an error writes nothing");
        pdfgen_doc_free(doc);
    }
}

#[test]
fn header_footer_readers_return_the_set_text_unexpanded_and_the_band_font_codes() {
    unsafe {
        let doc = pdfgen_doc_new();
        let mut font = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        let slots = [
            (PDFGEN_SLOT_HEADER_LEFT, "Bericht – {page}/{pages}"),
            (PDFGEN_SLOT_HEADER_RIGHT, "日本語 {{literal}}"),
            (PDFGEN_SLOT_FOOTER_CENTER, "Page {page}"),
        ];
        for (slot, text) in slots {
            assert_eq!(pdfgen_doc_set_page_text(doc, slot, cs(text).as_ptr()), PDFGEN_OK, "{}", last_error());
        }
        for slot in PDFGEN_SLOT_HEADER_LEFT..=PDFGEN_SLOT_FOOTER_RIGHT {
            let want = slots.iter().find(|(s, _)| *s == slot).map(|(_, t)| t.to_string());
            assert_eq!(read_text(pdfgen_doc_get_page_text, doc, slot), want, "slot {slot}");
        }
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_HEADER_LEFT, ptr::null()), PDFGEN_OK);
        assert_eq!(read_text(pdfgen_doc_get_page_text, doc, PDFGEN_SLOT_HEADER_LEFT), None);
        assert_eq!(pdfgen_doc_set_page_text(doc, PDFGEN_SLOT_FOOTER_CENTER, cs("bad {x}").as_ptr()), PDFGEN_ERR_ARG);
        assert_eq!(read_text(pdfgen_doc_get_page_text, doc, PDFGEN_SLOT_FOOTER_CENTER).as_deref(), Some("Page {page}"));

        // Header in an added font at 12.5, footer in Courier-Bold at 7; the two bands are independent.
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_HEADER, font, 12.5), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 3, 7.0), PDFGEN_OK);
        let (mut f, mut s) = (-1, -1.0f32);
        assert_eq!(pdfgen_doc_get_page_band_style(doc, PDFGEN_BAND_HEADER, &mut f, &mut s), PDFGEN_OK);
        assert_eq!((f, s), (font, 12.5));
        assert_eq!(pdfgen_doc_get_page_band_style(doc, PDFGEN_BAND_FOOTER, &mut f, &mut s), PDFGEN_OK);
        assert_eq!((f, s), (3, 7.0));
        // A rejected size keeps the old style.
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_FOOTER, 1, 99.0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_get_page_band_style(doc, PDFGEN_BAND_FOOTER, &mut f, &mut s), PDFGEN_OK);
        assert_eq!((f, s), (3, 7.0));

        assert_eq!(pdfgen_doc_set_page_numbering(doc, 41, 1), PDFGEN_OK);
        let (mut first, mut skip) = (0u32, -1);
        assert_eq!(pdfgen_doc_get_page_numbering(doc, &mut first, &mut skip), PDFGEN_OK);
        assert_eq!((first, skip), (41, 1));
        assert_eq!(pdfgen_doc_set_page_numbering(doc, 1_000_001, 0), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_get_page_numbering(doc, &mut first, &mut skip), PDFGEN_OK);
        assert_eq!((first, skip), (41, 1), "a rejected numbering changes nothing");
        // Changing the numbering did not touch the slots or the band styles.
        assert_eq!(read_text(pdfgen_doc_get_page_text, doc, PDFGEN_SLOT_HEADER_RIGHT).as_deref(), Some("日本語 {{literal}}"));
        pdfgen_doc_free(doc);
    }
}

#[test]
fn conformance_and_encryption_levels_read_back_and_a_rejected_change_keeps_the_old_value() {
    unsafe {
        let doc = pdfgen_doc_new();
        assert_eq!(pdfgen_doc_set_pdfa(doc, PDFGEN_PDFA_4), PDFGEN_OK);
        assert_eq!(pdfgen_doc_set_pdfua(doc, PDFGEN_PDFUA_2), PDFGEN_OK);
        let (mut a, mut u) = (-1, -1);
        assert_eq!(pdfgen_doc_get_pdfa(doc, &mut a), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_pdfua(doc, &mut u), PDFGEN_OK);
        assert_eq!((a, u), (PDFGEN_PDFA_4, PDFGEN_PDFUA_2));
        assert_eq!(pdfgen_doc_set_pdfa(doc, 3), PDFGEN_ERR_ARG);
        assert_eq!(pdfgen_doc_get_pdfa(doc, &mut a), PDFGEN_OK);
        assert_eq!(a, PDFGEN_PDFA_4);
        assert_eq!(pdfgen_doc_set_pdfa(doc, PDFGEN_PDFA_OFF), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_pdfa(doc, &mut a), PDFGEN_OK);
        assert_eq!(a, PDFGEN_PDFA_OFF);

        let (mut level, mut perms) = (-1, -1);
        let permissions = PDFGEN_PERM_PRINT | PDFGEN_PERM_ACCESSIBILITY;
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("user pw"), Some("owner pw"), permissions), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_encryption(doc, &mut level, &mut perms), PDFGEN_OK);
        assert_eq!((level, perms), (PDFGEN_ENCRYPT_AES256, permissions));
        // A configuration that protects nothing is refused and the old settings stay readable.
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_AES256, Some("same"), Some("same"), PDFGEN_PERM_PRINT), PDFGEN_ERR_CORE);
        assert_eq!(pdfgen_doc_get_encryption(doc, &mut level, &mut perms), PDFGEN_OK);
        assert_eq!((level, perms), (PDFGEN_ENCRYPT_AES256, permissions));
        assert_eq!(set_encryption(doc, PDFGEN_ENCRYPT_OFF, None, None, PDFGEN_PERM_ALL), PDFGEN_OK);
        assert_eq!(pdfgen_doc_get_encryption(doc, &mut level, &mut perms), PDFGEN_OK);
        assert_eq!((level, perms), (PDFGEN_ENCRYPT_OFF, 0));
        pdfgen_doc_free(doc);
    }
}

#[test]
fn font_names_of_built_in_and_added_fonts() {
    unsafe {
        let doc = pdfgen_doc_new();
        let other = pdfgen_doc_new();
        let name = |doc, code| read_text(pdfgen_doc_font_name, doc, code);
        assert_eq!(name(doc, 0).as_deref(), Some("Helvetica"));
        assert_eq!(name(doc, 1).as_deref(), Some("Helvetica-Bold"));
        assert_eq!(name(doc, 2).as_deref(), Some("Courier"));
        assert_eq!(name(doc, 3).as_deref(), Some("Courier-Bold"));
        let mut font = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        assert_eq!(name(doc, font).as_deref(), Some("PdfgenTest-Regular"));
        let (mut d, mut l) = (ptr::null_mut(), 0usize);
        assert_eq!(pdfgen_doc_font_name(other, font, &mut d, &mut l), PDFGEN_ERR_ARG, "a code is per document");
        pdfgen_doc_free(doc);
        pdfgen_doc_free(other);
    }
}

#[test]
fn text_width_of_built_in_faces_is_the_sum_of_afm_advances() {
    unsafe {
        let doc = pdfgen_doc_new();
        // Helvetica: H 722, e 556, l 222, l 222, o 556 = 2278. Helvetica-Bold: 722 + 556 + 278 + 278 + 611 = 2445.
        // Courier faces: 600 per character.
        let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-3, "got {got}, want {want}");
        near(width(doc, "Hello", 0, 12.0), 2278.0 * 12.0 / 1000.0);
        near(width(doc, "Hello", 1, 10.0), 24.45);
        near(width(doc, "Hello", 2, 10.0), 30.0);
        near(width(doc, "Hello", 3, 20.0), 60.0);
        near(width(doc, "", 0, 12.0), 0.0);
        near(width(doc, "a b", 0, 1000.0), 556.0 + 278.0 + 556.0);
        // Latin-1 passes through: the AFM width of the glyph at that WinAnsi code (e acute is 556 in Helvetica).
        near(width(doc, "\u{e9}", 0, 1000.0), 556.0);
        near(width(doc, "\u{e9}", 3, 1000.0), 600.0);

        // Every character that is not WinAnsi-printable is written and measured as "?": 556 in Helvetica, 611 in
        // the bold face, once per character (a surrogate pair's emoji is one character, not two).
        let q = width(doc, "?", 0, 1000.0);
        near(q, 556.0);
        near(width(doc, "?", 1, 1000.0), 611.0);
        for c in ["\u{20ac}", "\u{2014}", "\u{4e2d}", "\u{416}", "\u{1f600}", "\n", "\t", "\u{85}", "\u{7f}"] {
            near(width(doc, c, 0, 1000.0), q);
            near(width(doc, &format!("a{c}b"), 0, 1000.0), 556.0 + 556.0 + 556.0);
        }
        near(width(doc, "\u{4e2d}\u{416}", 1, 1000.0), 2.0 * 611.0);
        pdfgen_doc_free(doc);
    }
}

#[test]
fn text_width_in_an_added_font_uses_its_advances_and_its_own_code() {
    unsafe {
        let doc = pdfgen_doc_new();
        let other = pdfgen_doc_new();
        let mut font = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut font), PDFGEN_OK);
        // The fixture font: A 600, B 650, C 700, space 300, W 1000, i 100, Cyrillic zhe 800, CJK zhong 1000, glyph 0 500.
        let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-3, "got {got}, want {want}");
        near(width(doc, "ABC", font, 10.0), 19.5);
        near(width(doc, "A W i", font, 1000.0), 600.0 + 300.0 + 1000.0 + 300.0 + 100.0);
        near(width(doc, "\u{416}\u{4e2d}", font, 1000.0), 1800.0);
        // No glyph: the advance of glyph 0, which is what is drawn, not the "?" of a built-in face.
        near(width(doc, "Z", font, 1000.0), 500.0);
        near(width(doc, "AZ", font, 10.0), 11.0);
        // The same text in a built-in face is different: the code selects the font.
        assert!((width(doc, "ABC", 0, 10.0) - 19.5).abs() > 0.1);
        let mut w = -1.0f32;
        assert_eq!(pdfgen_doc_text_width(other, cs("A").as_ptr(), font, 10.0, &mut w), PDFGEN_ERR_ARG);
        assert_eq!(w, -1.0);
        pdfgen_doc_free(doc);
        pdfgen_doc_free(other);
    }
}

#[test]
fn text_width_rejects_bad_arguments_and_writes_nothing() {
    unsafe {
        let doc = pdfgen_doc_new();
        let ok = cs("x");
        let mut w = -7.0f32;
        assert_eq!(pdfgen_doc_text_width(ptr::null(), ok.as_ptr(), 0, 12.0, &mut w), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_text_width(doc, ptr::null(), 0, 12.0, &mut w), PDFGEN_ERR_NULL);
        assert_eq!(pdfgen_doc_text_width(doc, ok.as_ptr(), 0, 12.0, ptr::null_mut()), PDFGEN_ERR_NULL);
        let bad_utf8 = CString::new(vec![0xFFu8, 0xFE]).unwrap();
        assert_eq!(pdfgen_doc_text_width(doc, bad_utf8.as_ptr(), 0, 12.0, &mut w), PDFGEN_ERR_UTF8);
        for code in [99, -1, 1_000_000, i32::MIN] {
            assert_eq!(pdfgen_doc_text_width(doc, ok.as_ptr(), code, 12.0, &mut w), PDFGEN_ERR_ARG, "code {code}");
        }
        for size in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(pdfgen_doc_text_width(doc, ok.as_ptr(), 0, size, &mut w), PDFGEN_ERR_ARG, "size {size}");
        }
        // A finite size whose width overflows f32 is an error, not an infinity handed to the caller.
        let wide = cs(&"W".repeat(10));
        assert_eq!(pdfgen_doc_text_width(doc, wide.as_ptr(), 0, f32::MAX, &mut w), PDFGEN_ERR_ARG);
        assert!(last_error().contains("not finite"), "{}", last_error());
        assert_eq!(w, -7.0, "an error writes nothing");
        pdfgen_doc_free(doc);
    }
}
