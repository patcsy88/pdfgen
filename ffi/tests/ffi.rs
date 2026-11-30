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
        assert_eq!(pdfgen_doc_add_text(doc, cs("x").as_ptr(), 9, 12.0), PDFGEN_ERR_ARG);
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
        assert!(code >= 4, "an added font's code is 4 or more, got {code}");
        let mut second = 0;
        assert_eq!(pdfgen_doc_add_font(doc, FIXTURE_FONT.as_ptr(), FIXTURE_FONT.len(), &mut second), PDFGEN_OK);
        assert!(second >= 4 && second != code, "the second font gets its own code, got {second} and {code}");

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
        assert!(code >= 4);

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
        assert_eq!(pdfgen_doc_set_page_band_style(doc, PDFGEN_BAND_HEADER, 4, 9.0), PDFGEN_ERR_ARG);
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
