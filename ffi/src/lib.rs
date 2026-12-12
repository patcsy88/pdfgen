//! C ABI over `pdfgen-core`.
//!
//! Conventions
//! - Handles are opaque pointers; free each with its matching `*_free`.
//! - Functions returning `i32` return 0 on success, a negative code on failure;
//!   the message is available from `pdfgen_last_error` (thread-local, valid until
//!   the next pdfgen call on the same thread).
//! - Strings are NUL-terminated UTF-8.
//! - Panics never cross the boundary; they become `PDFGEN_ERR_PANIC`.

use pdfgen_core::{
    AnnotKind, Block, ButtonAction, Document, Encryption, EncryptionLevel, Error, Field, FieldKind, Font, FontId, FontRef, HeaderFooter, HtmlOptions, Image, Link, PdfaLevel, PdfuaLevel, Permissions, Svg,
    Table, Timestamp, MAX_BOOKMARK_LEVEL, MAX_PASSWORD_BYTES,
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};

pub const PDFGEN_OK: i32 = 0;
pub const PDFGEN_ERR_NULL: i32 = -1;
pub const PDFGEN_ERR_UTF8: i32 = -2;
pub const PDFGEN_ERR_ARG: i32 = -3;
pub const PDFGEN_ERR_CORE: i32 = -4;
pub const PDFGEN_ERR_PANIC: i32 = -5;

/// Limit ids for `pdfgen_doc_set_limit` and `pdfgen_doc_get_limit`.
pub const PDFGEN_LIMIT_PAGES: i32 = 0;
pub const PDFGEN_LIMIT_CONTENT_BYTES: i32 = 1;
pub const PDFGEN_LIMIT_COLUMNS: i32 = 2;
pub const PDFGEN_LIMIT_FONTS: i32 = 3;
pub const PDFGEN_LIMIT_FONT_FILE_BYTES: i32 = 4;

/// Field ids for `pdfgen_doc_set_metadata`.
pub const PDFGEN_META_TITLE: i32 = 0;
pub const PDFGEN_META_AUTHOR: i32 = 1;
pub const PDFGEN_META_SUBJECT: i32 = 2;
pub const PDFGEN_META_KEYWORDS: i32 = 3;
pub const PDFGEN_META_CREATOR: i32 = 4;
pub const PDFGEN_META_PRODUCER: i32 = 5;
pub const PDFGEN_META_LANGUAGE: i32 = 6;
pub const PDFGEN_META_CREATED: i32 = 7;
pub const PDFGEN_META_MODIFIED: i32 = 8;

/// Slot ids for `pdfgen_doc_set_page_text`.
pub const PDFGEN_SLOT_HEADER_LEFT: i32 = 0;
pub const PDFGEN_SLOT_HEADER_CENTER: i32 = 1;
pub const PDFGEN_SLOT_HEADER_RIGHT: i32 = 2;
pub const PDFGEN_SLOT_FOOTER_LEFT: i32 = 3;
pub const PDFGEN_SLOT_FOOTER_CENTER: i32 = 4;
pub const PDFGEN_SLOT_FOOTER_RIGHT: i32 = 5;

/// Band ids for `pdfgen_doc_set_page_band_style`.
pub const PDFGEN_BAND_HEADER: i32 = 0;
pub const PDFGEN_BAND_FOOTER: i32 = 1;
pub const PDFGEN_LINK_URI: i32 = 0;
pub const PDFGEN_LINK_ANCHOR: i32 = 1;

/// Levels for `pdfgen_doc_set_pdfa`.
pub const PDFGEN_PDFA_OFF: i32 = 0;
pub const PDFGEN_PDFA_4: i32 = 4;

/// Levels for `pdfgen_doc_set_pdfua`.
pub const PDFGEN_PDFUA_OFF: i32 = 0;
pub const PDFGEN_PDFUA_2: i32 = 2;

/// Levels for `pdfgen_doc_set_encryption`.
pub const PDFGEN_ENCRYPT_OFF: i32 = 0;
pub const PDFGEN_ENCRYPT_AES256: i32 = 1;

/// Permission flags for `pdfgen_doc_set_encryption`, added together. Each is a bit of the `/P` entry of the file,
/// except `PDFGEN_PERM_ACCESSIBILITY`, which changes nothing: PDF 2.0 deprecates bit 10 and requires every file to
/// set it, so it is always granted.
pub const PDFGEN_PERM_PRINT: i32 = 1;
pub const PDFGEN_PERM_MODIFY: i32 = 2;
pub const PDFGEN_PERM_COPY: i32 = 4;
pub const PDFGEN_PERM_ANNOTATE: i32 = 8;
pub const PDFGEN_PERM_FILL_FORMS: i32 = 16;
pub const PDFGEN_PERM_ACCESSIBILITY: i32 = 32;
pub const PDFGEN_PERM_ASSEMBLE: i32 = 64;
pub const PDFGEN_PERM_PRINT_HQ: i32 = 128;
pub const PDFGEN_PERM_ALL: i32 = 255;

/// Kinds for `pdfgen_doc_annotate_last`.
pub const PDFGEN_ANNOT_HIGHLIGHT: i32 = 0;
pub const PDFGEN_ANNOT_UNDERLINE: i32 = 1;
pub const PDFGEN_ANNOT_STRIKEOUT: i32 = 2;
pub const PDFGEN_ANNOT_NOTE: i32 = 3;

/// Flags for the `pdfgen_doc_add_*` field functions.
pub const PDFGEN_FIELD_FLAG_REQUIRED: i32 = 1;
pub const PDFGEN_FIELD_FLAG_READONLY: i32 = 2;
pub const PDFGEN_FIELD_FLAG_MULTILINE: i32 = 4;
pub const PDFGEN_FIELD_FLAG_MULTISELECT: i32 = 8;

/// Actions for `pdfgen_doc_add_push_button`.
pub const PDFGEN_BUTTON_NONE: i32 = 0;
pub const PDFGEN_BUTTON_SUBMIT: i32 = 1;
pub const PDFGEN_BUTTON_RESET: i32 = 2;
pub const PDFGEN_BUTTON_URI: i32 = 3;

/// Flags for `pdfgen_doc_add_html`.
pub const PDFGEN_HTML_BOOKMARKS: i32 = 1;

/// Longest HTML `pdfgen_doc_add_html` takes, in bytes (the limit of the core's HTML parser).
const HTML_MAX_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_error(msg: impl Into<Vec<u8>>) {
    let c = CString::new(msg).unwrap_or_else(|e| {
        let v: Vec<u8> = e.into_vec().into_iter().filter(|&b| b != 0).collect();
        CString::new(v).unwrap()
    });
    // `try_with` fails instead of panicking once this thread's storage is destroyed (a pdfgen call from
    // another thread-local's destructor); a panic here would escape `guard` and cross the C boundary.
    let _ = LAST_ERROR.try_with(|l| *l.borrow_mut() = c);
}

fn fail(code: i32, msg: &str) -> i32 {
    set_error(msg);
    code
}

/// Runs `f`, converting panics to `PDFGEN_ERR_PANIC`.
fn guard(f: impl FnOnce() -> i32) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(c) => c,
        Err(_) => fail(PDFGEN_ERR_PANIC, "internal panic"),
    }
}

unsafe fn cstr<'a>(p: *const c_char) -> Result<&'a str, i32> {
    if p.is_null() {
        return Err(fail(PDFGEN_ERR_NULL, "null string pointer"));
    }
    CStr::from_ptr(p)
        .to_str()
        .map_err(|_| fail(PDFGEN_ERR_UTF8, "string is not valid UTF-8"))
}

/// Like [`cstr`], but NULL is the empty string.
unsafe fn cstr_or_empty<'a>(p: *const c_char) -> Result<&'a str, i32> {
    if p.is_null() {
        Ok("")
    } else {
        cstr(p)
    }
}

/// The checks of `bytes` that do not touch the data: a NULL pointer with a length, and a length no slice can
/// have (above `isize::MAX`, which `slice::from_raw_parts` forbids).
fn check_len(p: *const u8, len: usize) -> Result<(), i32> {
    if p.is_null() && len != 0 {
        return Err(fail(PDFGEN_ERR_NULL, "null data pointer"));
    }
    if len > isize::MAX as usize {
        return Err(fail(PDFGEN_ERR_ARG, "data length is larger than isize::MAX"));
    }
    Ok(())
}

unsafe fn bytes<'a>(p: *const u8, len: usize) -> Result<&'a [u8], i32> {
    check_len(p, len)?;
    Ok(if len == 0 { &[] } else { std::slice::from_raw_parts(p, len) })
}

/// First code `pdfgen_doc_add_font` hands out; 0 to 3 are the built-in faces.
const FIRST_FONT_CODE: i32 = Font::ALL.len() as i32;

/// Next code from `counter`, which wraps from `i32::MAX` back to [`FIRST_FONT_CODE`] and so never runs out. A
/// compare-exchange loop rather than `fetch_update`, which newer toolchains deprecate and the minimum supported one
/// lacks a replacement for.
fn next_font_code(counter: &AtomicI32) -> i32 {
    let mut cur = counter.load(Ordering::Relaxed);
    loop {
        let next = if cur == i32::MAX { FIRST_FONT_CODE } else { cur + 1 };
        match counter.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return cur,
            Err(seen) => cur = seen,
        }
    }
}

/// A code for a font being added to a document that already holds `held`: the next from `counter` that it does not
/// hold. A document holds at most 64 fonts, so this ends at once; the wrap of the counter would otherwise make
/// two fonts of one document share a code after 2^31 fonts were added to the process.
fn font_code_for<T>(counter: &AtomicI32, held: &[(i32, T)]) -> i32 {
    loop {
        let code = next_font_code(counter);
        if !held.iter().any(|(c, _)| *c == code) {
            return code;
        }
    }
}

/// Source of the codes `pdfgen_doc_add_font` hands out. Process-wide, not per document, so a code from one
/// document is not one of another's unless 2^31 fonts were added in between: a wrapper (or a C caller) that mixes
/// them up gets `PDFGEN_ERR_ARG` and not another document's font.
static NEXT_FONT_CODE: AtomicI32 = AtomicI32::new(FIRST_FONT_CODE);

/// Built-in faces are codes 0 to 3; any other code must be one `pdfgen_doc_add_font` returned for this
/// document.
fn font_from(doc: &PdfgenDoc, code: i32) -> Result<FontRef, i32> {
    if let Some(font) = usize::try_from(code).ok().and_then(|c| Font::ALL.get(c)) {
        return Ok(FontRef::Standard(*font));
    }
    doc.1
        .iter()
        .find(|(c, _)| *c == code)
        .map(|&(_, id)| FontRef::Custom(id))
        .ok_or_else(|| fail(PDFGEN_ERR_ARG, "font code out of range"))
}

macro_rules! tri {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(c) => return c,
        }
    };
}

/// Opaque document handle.
pub struct PdfgenDoc(Document, Vec<(i32, FontId)>);

/// Opaque table builder handle.
pub struct PdfgenTable(Table);

/// Last error message for this thread; never NULL. Do not free.
#[no_mangle]
pub extern "C" fn pdfgen_last_error() -> *const c_char {
    // After the thread's storage is destroyed there is no message; hand back an empty static string.
    LAST_ERROR.try_with(|l| l.borrow().as_ptr()).unwrap_or(b"\0".as_ptr().cast())
}

/// Library version, static NUL-terminated string. Do not free.
#[no_mangle]
pub extern "C" fn pdfgen_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

#[no_mangle]
pub extern "C" fn pdfgen_doc_new() -> *mut PdfgenDoc {
    Box::into_raw(Box::new(PdfgenDoc(Document::new(), Vec::new())))
}

/// # Safety
/// `doc` must be NULL or a pointer from `pdfgen_doc_new` not yet freed.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_free(doc: *mut PdfgenDoc) {
    if !doc.is_null() {
        drop(Box::from_raw(doc));
    }
}

/// `font`: 0 Helvetica, 1 Helvetica-Bold, 2 Courier, 3 Courier-Bold, or a code from `pdfgen_doc_add_font`
/// for this same document.
///
/// # Safety
/// `doc` valid handle; `text` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_text(doc: *mut PdfgenDoc, text: *const c_char, font: i32, size: f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let text = tri!(cstr(text));
        let font = tri!(font_from(doc, font));
        if !(size.is_finite() && size > 0.0) {
            return fail(PDFGEN_ERR_ARG, "font size must be positive and finite");
        }
        doc.0.add_text(text, font, size);
        PDFGEN_OK
    })
}

/// Adds a TrueType font (copied). On success `*out_font` is a font code for `pdfgen_doc_add_text`, 4 or more
/// and valid for this document only; on failure it is -1.
///
/// # Safety
/// `doc` valid handle; `data` points to `len` readable bytes (NULL only if `len` is 0) that stay unchanged
/// during the call; `out_font` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_font(doc: *mut PdfgenDoc, data: *const u8, len: usize, out_font: *mut i32) -> i32 {
    guard(|| {
        if out_font.is_null() {
            return fail(PDFGEN_ERR_NULL, "null output pointer");
        }
        *out_font = -1;
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let data = tri!(bytes(data, len));
        // The document's own limits are checked before the copy, so an oversize buffer is never duplicated.
        // The rules and messages live in core.
        if let Err(e) = doc.0.check_font_len(data.len()) {
            return fail(PDFGEN_ERR_CORE, &e.to_string());
        }
        match doc.0.add_font(data.to_vec()) {
            Ok(id) => {
                let code = font_code_for(&NEXT_FONT_CODE, &doc.1);
                doc.1.push((code, id));
                *out_font = code;
                PDFGEN_OK
            }
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Gives a font added with `pdfgen_doc_add_font` a name for the CSS `font-family` of `pdfgen_doc_add_html`.
/// `font` must be a code from `pdfgen_doc_add_font` for this document: a built-in code (0 to 3) is already
/// named by the engine (Helvetica, Arial, sans-serif, Courier, monospace). A bad name (empty, over 64 bytes, a
/// control character, comma, quote or backslash), a name already taken or a font code that is not this
/// document's is `PDFGEN_ERR_ARG`, with the reason in `pdfgen_last_error`; the document is unchanged.
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_name_font(doc: *mut PdfgenDoc, name: *const c_char, font: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let FontRef::Custom(id) = tri!(font_from(doc, font)) else {
            return fail(PDFGEN_ERR_ARG, "a built-in font already has its names; name an added font");
        };
        match doc.0.name_font(name, id) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadFont(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Sets the PDF/A level `pdfgen_doc_render` conforms to: `PDFGEN_PDFA_OFF` (the default; an ordinary PDF 2.0
/// file) or `PDFGEN_PDFA_4` (PDF/A-4). Any other value is `PDFGEN_ERR_ARG` and the level stays. A PDF/A document
/// that cannot conform (text, a table or a header or footer in a built-in face, an SVG with text, a character
/// the added font lacks) fails `pdfgen_doc_render` with `PDFGEN_ERR_CORE` and a message naming the block.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_pdfa(doc: *mut PdfgenDoc, level: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let level = match level {
            PDFGEN_PDFA_OFF => None,
            PDFGEN_PDFA_4 => Some(PdfaLevel::A4),
            _ => return fail(PDFGEN_ERR_ARG, "unknown PDF/A level"),
        };
        doc.0.set_pdfa(level);
        PDFGEN_OK
    })
}

/// Sets one limit of the document. `limit` is a `PDFGEN_LIMIT_*` id; the value must lie between its floor
/// and its ceiling (see `pdfgen.h`), else `PDFGEN_ERR_ARG`. A value above the current limit is accepted too.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_limit(doc: *mut PdfgenDoc, limit: i32, value: usize) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let mut limits = doc.0.limits();
        match limit {
            PDFGEN_LIMIT_PAGES => limits.max_pages = value,
            PDFGEN_LIMIT_CONTENT_BYTES => limits.max_content_bytes = value,
            PDFGEN_LIMIT_COLUMNS => limits.max_columns = value,
            PDFGEN_LIMIT_FONTS => limits.max_fonts = value,
            PDFGEN_LIMIT_FONT_FILE_BYTES => limits.max_font_file_bytes = value,
            _ => return fail(PDFGEN_ERR_ARG, "unknown limit id"),
        }
        match doc.0.set_limits(limits) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadLimit(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Reads one limit of the document. On failure `*out_value` is 0.
///
/// # Safety
/// `doc` valid handle; `out_value` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_limit(doc: *const PdfgenDoc, limit: i32, out_value: *mut usize) -> i32 {
    guard(|| {
        if out_value.is_null() {
            return fail(PDFGEN_ERR_NULL, "null output pointer");
        }
        *out_value = 0;
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let limits = doc.0.limits();
        *out_value = match limit {
            PDFGEN_LIMIT_PAGES => limits.max_pages,
            PDFGEN_LIMIT_CONTENT_BYTES => limits.max_content_bytes,
            PDFGEN_LIMIT_COLUMNS => limits.max_columns,
            PDFGEN_LIMIT_FONTS => limits.max_fonts,
            PDFGEN_LIMIT_FONT_FILE_BYTES => limits.max_font_file_bytes,
            _ => return fail(PDFGEN_ERR_ARG, "unknown limit id"),
        };
        PDFGEN_OK
    })
}

/// Sets or clears one metadata field. `field` is a `PDFGEN_META_*` id; `value` is NUL-terminated UTF-8, or
/// NULL or "" to clear the field. `PDFGEN_META_CREATED` and `PDFGEN_META_MODIFIED` take an ISO 8601 string
/// such as `2026-11-29T14:45:26+08:00` or `...Z`. A rejected value leaves the old metadata unchanged.
///
/// # Safety
/// `doc` valid handle; `value` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_metadata(doc: *mut PdfgenDoc, field: i32, value: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        if !(PDFGEN_META_TITLE..=PDFGEN_META_MODIFIED).contains(&field) {
            return fail(PDFGEN_ERR_ARG, "unknown metadata field id");
        }
        let text = if value.is_null() { "" } else { tri!(cstr(value)) };
        let text = if text.is_empty() { None } else { Some(text) };
        let mut meta = doc.0.metadata().clone();
        let text_slot = match field {
            PDFGEN_META_TITLE => Some(&mut meta.title),
            PDFGEN_META_AUTHOR => Some(&mut meta.author),
            PDFGEN_META_SUBJECT => Some(&mut meta.subject),
            PDFGEN_META_KEYWORDS => Some(&mut meta.keywords),
            PDFGEN_META_CREATOR => Some(&mut meta.creator),
            PDFGEN_META_PRODUCER => Some(&mut meta.producer),
            PDFGEN_META_LANGUAGE => Some(&mut meta.language),
            _ => None,
        };
        if let Some(slot) = text_slot {
            *slot = text.map(str::to_owned);
        } else {
            let ts = match text.map(Timestamp::parse).transpose() {
                Ok(ts) => ts,
                Err(e) => return fail(PDFGEN_ERR_ARG, &e.to_string()),
            };
            if field == PDFGEN_META_CREATED {
                meta.created = ts;
            } else {
                meta.modified = ts;
            }
        }
        match doc.0.set_metadata(meta) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadMetadata(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Applies `change` to a copy of the document's header and footer and sets it, keeping the old value if core
/// rejects it.
fn update_header_footer(doc: &mut PdfgenDoc, change: impl FnOnce(&mut HeaderFooter)) -> i32 {
    let mut hf = doc.0.header_footer().clone();
    change(&mut hf);
    match doc.0.set_header_footer(hf) {
        Ok(()) => PDFGEN_OK,
        Err(e @ Error::BadHeaderFooter(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
        Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
    }
}

/// Sets or clears the text of one header or footer slot. `slot` is a `PDFGEN_SLOT_*` id; `text` is
/// NUL-terminated UTF-8 with the placeholders `{page}`, `{pages}`, `{{` and `}}`, or NULL or "" to clear the
/// slot. A rejected text leaves the old one unchanged.
///
/// # Safety
/// `doc` valid handle; `text` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_page_text(doc: *mut PdfgenDoc, slot: i32, text: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        if !(PDFGEN_SLOT_HEADER_LEFT..=PDFGEN_SLOT_FOOTER_RIGHT).contains(&slot) {
            return fail(PDFGEN_ERR_ARG, "unknown page text slot id");
        }
        let text = if text.is_null() { "" } else { tri!(cstr(text)) };
        let text = if text.is_empty() { None } else { Some(text.to_owned()) };
        update_header_footer(doc, |hf| {
            let band = if slot < PDFGEN_SLOT_FOOTER_LEFT { &mut hf.header } else { &mut hf.footer };
            match slot % 3 {
                0 => band.left = text,
                1 => band.center = text,
                _ => band.right = text,
            }
        })
    })
}

/// Sets the font and size of the header or the footer. `band` is a `PDFGEN_BAND_*` id; `font` is a built-in
/// code or a code from `pdfgen_doc_add_font` for this document, as for `pdfgen_doc_add_text`. A rejected
/// value leaves the old style unchanged.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_page_band_style(doc: *mut PdfgenDoc, band: i32, font: i32, size: f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        if !(PDFGEN_BAND_HEADER..=PDFGEN_BAND_FOOTER).contains(&band) {
            return fail(PDFGEN_ERR_ARG, "unknown page band id");
        }
        let font = tri!(font_from(doc, font));
        update_header_footer(doc, |hf| {
            let b = if band == PDFGEN_BAND_HEADER { &mut hf.header } else { &mut hf.footer };
            b.font = font;
            b.size = size;
        })
    })
}

/// Sets the number `{page}` shows on the first page and whether the first page is left without header and
/// footer (nonzero `skip_first_page`). A number above 1 000 000 is rejected and the old values stay.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_page_numbering(doc: *mut PdfgenDoc, first_page_number: u32, skip_first_page: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        update_header_footer(doc, |hf| {
            hf.first_page_number = first_page_number;
            hf.skip_first_page = skip_first_page != 0;
        })
    })
}

/// Sets the page size and the four margins of every page, in points. The old page stays when a value is
/// rejected (a side outside 72 to 14400, a margin that is negative or NaN, or a text area under 36 pt wide or
/// tall). Call it before `pdfgen_doc_add_html`.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_page(
    doc: *mut PdfgenDoc,
    width: f32,
    height: f32,
    margin_top: f32,
    margin_right: f32,
    margin_bottom: f32,
    margin_left: f32,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let mut page = doc.0.page();
        page.width = width;
        page.height = height;
        page.margin_top = margin_top;
        page.margin_right = margin_right;
        page.margin_bottom = margin_bottom;
        page.margin_left = margin_left;
        match doc.0.set_page(page) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadDimension(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_page_break(doc: *mut PdfgenDoc) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        doc.0.add_page_break();
        PDFGEN_OK
    })
}

/// Names the place of the next content (the top of its first line, row or image) so a link can point at it.
/// The name is checked by `pdfgen_doc_render`.
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_anchor(doc: *mut PdfgenDoc, name: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        doc.0.add_anchor(name);
        PDFGEN_OK
    })
}

/// Adds a bookmark for the place of the next content. `level` is 1 to `MAX_BOOKMARK_LEVEL`; its order against
/// the other bookmarks and the title are checked by `pdfgen_doc_render`.
///
/// # Safety
/// `doc` valid handle; `title` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_bookmark(doc: *mut PdfgenDoc, title: *const c_char, level: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let title = tri!(cstr(title));
        let level = match u8::try_from(level) {
            Ok(l) if (1..=MAX_BOOKMARK_LEVEL).contains(&l) => l,
            _ => return fail(PDFGEN_ERR_ARG, "bookmark level must be 1 to 8"),
        };
        doc.0.add_bookmark(title, level);
        PDFGEN_OK
    })
}

/// Makes the most recently added text, image or SVG block a link. `kind` is a `PDFGEN_LINK_*` id and `target` the
/// address or anchor name. A rejected link leaves the document unchanged.
///
/// # Safety
/// `doc` valid handle; `target` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_link_last(doc: *mut PdfgenDoc, kind: i32, target: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let target = tri!(cstr(target));
        let link = match kind {
            PDFGEN_LINK_URI => Link::Uri(target.to_owned()),
            PDFGEN_LINK_ANCHOR => Link::Anchor(target.to_owned()),
            _ => return fail(PDFGEN_ERR_ARG, "unknown link kind id"),
        };
        match doc.0.link_last(link) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadLink(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Adds an annotation to the most recently added block. `kind` is a `PDFGEN_ANNOT_*` id; `contents` is the
/// annotation text (1 to 4096 bytes). A rejected annotation is `PDFGEN_ERR_ARG` and leaves the document unchanged.
///
/// # Safety
/// `doc` valid handle; `contents` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_annotate_last(doc: *mut PdfgenDoc, kind: i32, contents: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let contents = tri!(cstr(contents));
        let kind = match kind {
            PDFGEN_ANNOT_HIGHLIGHT => AnnotKind::Highlight,
            PDFGEN_ANNOT_UNDERLINE => AnnotKind::Underline,
            PDFGEN_ANNOT_STRIKEOUT => AnnotKind::StrikeOut,
            PDFGEN_ANNOT_NOTE => AnnotKind::Note,
            _ => return fail(PDFGEN_ERR_ARG, "unknown annotation kind id"),
        };
        match doc.0.annotate_last(kind, contents) {
            Ok(()) => PDFGEN_OK,
            Err(e @ Error::BadAnnotation(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Checks a field size argument and the flags. The limits of the sizes are checked by `pdfgen_doc_render`.
fn check_field_args(width_pt: f32, height_pt: f32, flags: i32, extra: i32) -> Result<(), i32> {
    if !(width_pt.is_finite() && width_pt > 0.0 && height_pt.is_finite() && height_pt > 0.0) {
        return Err(fail(PDFGEN_ERR_ARG, "field size must be positive and finite"));
    }
    let known = PDFGEN_FIELD_FLAG_REQUIRED | PDFGEN_FIELD_FLAG_READONLY | extra;
    if flags & !known != 0 {
        return Err(fail(PDFGEN_ERR_ARG, "unknown field flag (MULTILINE is for text fields only, MULTISELECT for list boxes only)"));
    }
    Ok(())
}

unsafe fn opt_cstr<'a>(p: *const c_char) -> Result<Option<&'a str>, i32> {
    if p.is_null() {
        Ok(None)
    } else {
        cstr(p).map(Some)
    }
}

fn push_field(doc: &mut PdfgenDoc, name: &str, kind: FieldKind, width: f32, height: f32, flags: i32, tooltip: Option<&str>) -> i32 {
    doc.0.add_field(Field {
        name: name.to_owned(),
        kind,
        width,
        height,
        tooltip: tooltip.map(str::to_owned),
        required: flags & PDFGEN_FIELD_FLAG_REQUIRED != 0,
        read_only: flags & PDFGEN_FIELD_FLAG_READONLY != 0,
    });
    PDFGEN_OK
}

/// Adds a text field as a block. `value` and `tooltip` may be NULL (none). The field rules are checked by
/// `pdfgen_doc_render`.
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string; `value` and `tooltip` NULL or valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_text_field(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    value: *const c_char,
    width_pt: f32,
    height_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let value = tri!(opt_cstr(value)).unwrap_or("");
        let tooltip = tri!(opt_cstr(tooltip));
        tri!(check_field_args(width_pt, height_pt, flags, PDFGEN_FIELD_FLAG_MULTILINE));
        let kind = FieldKind::Text { value: value.to_owned(), multiline: flags & PDFGEN_FIELD_FLAG_MULTILINE != 0 };
        push_field(doc, name, kind, width_pt, height_pt, flags, tooltip)
    })
}

/// Adds a check box (`checked` nonzero: ticked) as a block, a square of `size_pt`.
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string; `tooltip` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_checkbox(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    checked: i32,
    size_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let tooltip = tri!(opt_cstr(tooltip));
        tri!(check_field_args(size_pt, size_pt, flags, 0));
        push_field(doc, name, FieldKind::Checkbox { checked: checked != 0 }, size_pt, size_pt, flags, tooltip)
    })
}

/// Adds one radio button of the group `group` (`selected` nonzero: this button is on) as a block, a square of
/// `size_pt`.
///
/// # Safety
/// `doc` valid handle; `group` and `export_value` valid NUL-terminated strings; `tooltip` NULL or a valid
/// NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_radio(
    doc: *mut PdfgenDoc,
    group: *const c_char,
    export_value: *const c_char,
    selected: i32,
    size_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let group = tri!(cstr(group));
        let export = tri!(cstr(export_value));
        let tooltip = tri!(opt_cstr(tooltip));
        tri!(check_field_args(size_pt, size_pt, flags, 0));
        let kind = FieldKind::Radio { group: group.to_owned(), export: export.to_owned(), selected: selected != 0 };
        push_field(doc, group, kind, size_pt, size_pt, flags, tooltip)
    })
}

/// Adds a drop-down as a block. `options` points to `n` NUL-terminated strings; `selected` is the index of the
/// chosen option or -1 for none (any other negative value is `PDFGEN_ERR_ARG`; an index past the options is
/// checked by `pdfgen_doc_render`).
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string; `options` points to `n` valid NUL-terminated strings
/// (may be NULL when `n` is 0); `tooltip` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_dropdown(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    options: *const *const c_char,
    n: usize,
    selected: i32,
    width_pt: f32,
    height_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let options = tri!(cells(options, n));
        let tooltip = tri!(opt_cstr(tooltip));
        let selected = match selected {
            -1 => None,
            s => match usize::try_from(s) {
                Ok(i) => Some(i),
                Err(_) => return fail(PDFGEN_ERR_ARG, "selected must be -1 or an option index"),
            },
        };
        tri!(check_field_args(width_pt, height_pt, flags, 0));
        push_field(doc, name, FieldKind::Dropdown { options, selected }, width_pt, height_pt, flags, tooltip)
    })
}

/// Adds a list box as a block. `options` points to `n` NUL-terminated strings; `selected` points to `n_selected`
/// option indexes (NULL only if `n_selected` is 0; a negative index is `PDFGEN_ERR_ARG`, an index past the options,
/// a repeated one, or several without `PDFGEN_FIELD_FLAG_MULTISELECT` is checked by `pdfgen_doc_render`).
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string; `options` points to `n` valid NUL-terminated strings
/// (may be NULL when `n` is 0); `selected` points to `n_selected` readable `int32_t` (may be NULL when
/// `n_selected` is 0); `tooltip` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_listbox(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    options: *const *const c_char,
    n: usize,
    selected: *const i32,
    n_selected: usize,
    width_pt: f32,
    height_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let options = tri!(cells(options, n));
        if selected.is_null() && n_selected != 0 {
            return fail(PDFGEN_ERR_NULL, "null selected pointer");
        }
        if n_selected > isize::MAX as usize / std::mem::size_of::<i32>() {
            return fail(PDFGEN_ERR_ARG, "the selected count is larger than any array can be");
        }
        let tooltip = tri!(opt_cstr(tooltip));
        let mut idx = Vec::with_capacity(n_selected);
        for k in 0..n_selected {
            match usize::try_from(*selected.add(k)) {
                Ok(i) => idx.push(i),
                Err(_) => return fail(PDFGEN_ERR_ARG, "a selected index is negative"),
            }
        }
        tri!(check_field_args(width_pt, height_pt, flags, PDFGEN_FIELD_FLAG_MULTISELECT));
        let multi_select = flags & PDFGEN_FIELD_FLAG_MULTISELECT != 0;
        push_field(doc, name, FieldKind::ListBox { options, selected: idx, multi_select }, width_pt, height_pt, flags, tooltip)
    })
}

/// Adds a push button as a block. `action` is a `PDFGEN_BUTTON_*` id; `target` is the address of `PDFGEN_BUTTON_SUBMIT`
/// and `PDFGEN_BUTTON_URI` (required, NULL is `PDFGEN_ERR_NULL`) and must be NULL for `PDFGEN_BUTTON_NONE` and
/// `PDFGEN_BUTTON_RESET` (`PDFGEN_ERR_ARG` otherwise). The field rules are checked by `pdfgen_doc_render`.
///
/// # Safety
/// `doc` valid handle; `name` and `caption` valid NUL-terminated strings; `target` and `tooltip` NULL or valid
/// NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_push_button(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    caption: *const c_char,
    action: i32,
    target: *const c_char,
    width_pt: f32,
    height_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let caption = tri!(cstr(caption));
        let target = tri!(opt_cstr(target));
        let tooltip = tri!(opt_cstr(tooltip));
        let action = match (action, target) {
            (PDFGEN_BUTTON_NONE, None) => ButtonAction::None,
            (PDFGEN_BUTTON_RESET, None) => ButtonAction::Reset,
            (PDFGEN_BUTTON_NONE | PDFGEN_BUTTON_RESET, Some(_)) => return fail(PDFGEN_ERR_ARG, "target must be NULL for the actions NONE and RESET"),
            (PDFGEN_BUTTON_SUBMIT, Some(t)) => ButtonAction::Submit { url: t.to_owned() },
            (PDFGEN_BUTTON_URI, Some(t)) => ButtonAction::Uri { uri: t.to_owned() },
            (PDFGEN_BUTTON_SUBMIT | PDFGEN_BUTTON_URI, None) => return fail(PDFGEN_ERR_NULL, "null target for the actions SUBMIT and URI"),
            _ => return fail(PDFGEN_ERR_ARG, "unknown button action id"),
        };
        tri!(check_field_args(width_pt, height_pt, flags, 0));
        push_field(doc, name, FieldKind::PushButton { caption: caption.to_owned(), action }, width_pt, height_pt, flags, tooltip)
    })
}

/// Adds an unsigned signature field as a block: a placeholder that a viewer or an external signing tool fills in.
///
/// # Safety
/// `doc` valid handle; `name` valid NUL-terminated string; `tooltip` NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_signature_field(
    doc: *mut PdfgenDoc,
    name: *const c_char,
    width_pt: f32,
    height_pt: f32,
    flags: i32,
    tooltip: *const c_char,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let name = tri!(cstr(name));
        let tooltip = tri!(opt_cstr(tooltip));
        tri!(check_field_args(width_pt, height_pt, flags, 0));
        push_field(doc, name, FieldKind::Signature, width_pt, height_pt, flags, tooltip)
    })
}

/// Sets the PDF/UA level `pdfgen_doc_render` conforms to: `PDFGEN_PDFUA_OFF` (the default) or `PDFGEN_PDFUA_2`
/// (PDF/UA-2, a tagged file). Any other value is `PDFGEN_ERR_ARG` and the level stays. A document that cannot
/// conform fails `pdfgen_doc_render` with `PDFGEN_ERR_CORE` and a message naming the block.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_pdfua(doc: *mut PdfgenDoc, level: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let level = match level {
            PDFGEN_PDFUA_OFF => None,
            PDFGEN_PDFUA_2 => Some(PdfuaLevel::Ua2),
            _ => return fail(PDFGEN_ERR_ARG, "unknown PDF/UA level"),
        };
        doc.0.set_pdfua(level);
        PDFGEN_OK
    })
}

/// Turns encryption on or off for `pdfgen_doc_render`. `level` is `PDFGEN_ENCRYPT_OFF` (the default: the file is not
/// encrypted; the passwords and `permissions` are ignored, and may be anything) or `PDFGEN_ENCRYPT_AES256` (AES-256,
/// standard security handler revision 6). `user_password` NULL is the empty password: anyone can open the file, and
/// the restrictions of `permissions` still apply. `owner_password` NULL means the same as the user password.
/// `permissions` is a sum of the `PDFGEN_PERM_*` flags and must lie in 0 to 255. `PDFGEN_PERM_ACCESSIBILITY` has no
/// effect (every file grants it), so a value with and without it gives the same file, and the permissions are
/// *restricted* when any other flag is missing. A password is at most 127 bytes of UTF-8 with no control character
/// and, like every string of this ABI, ends at its first NUL; it is used as its bytes (no SASLprep), so use printable
/// ASCII for one that must open in every reader.
///
/// Fails with `PDFGEN_ERR_NULL` for a NULL doc, `PDFGEN_ERR_UTF8` for a password that is not UTF-8,
/// `PDFGEN_ERR_ARG` for an unknown level, a `permissions` outside 0 to 255 or a password over 127 bytes, and
/// `PDFGEN_ERR_CORE`, with the reason in `pdfgen_last_error` (never a password), for a configuration that protects
/// nothing or a password the format cannot take: a control character (C0, DEL or C1) in a password; an empty user
/// password with permissions that are not restricted (anyone could open the file with every right); restricted
/// permissions with an owner password that is empty (NULL included) or equal to the user password (the owner is
/// then the user, so the restrictions bind nobody). An empty user password with a different, non-empty owner
/// password and restricted permissions is valid. On any failure the document keeps its previous settings.
/// `pdfgen_doc_render` also fails with `PDFGEN_ERR_CORE` in PDF/A mode, which forbids encryption; PDF/UA mode is fine
/// with any permissions.
///
/// # Safety
/// `doc` valid handle; each password NULL or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_set_encryption(
    doc: *mut PdfgenDoc,
    level: i32,
    user_password: *const c_char,
    owner_password: *const c_char,
    permissions: i32,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        match level {
            PDFGEN_ENCRYPT_OFF => {
                // Nothing else is read: the passwords and permissions are ignored, so they may be garbage.
                doc.0.set_encryption(None).expect("clearing the encryption cannot fail");
                return PDFGEN_OK;
            }
            PDFGEN_ENCRYPT_AES256 => {}
            _ => return fail(PDFGEN_ERR_ARG, "unknown encryption level"),
        }
        let Ok(bits) = u8::try_from(permissions) else {
            return fail(PDFGEN_ERR_ARG, "permissions must be a sum of the PDFGEN_PERM_* flags, 0 to 255");
        };
        let user = tri!(cstr_or_empty(user_password));
        let owner = tri!(cstr_or_empty(owner_password));
        for (what, pw) in [("user", user), ("owner", owner)] {
            if pw.len() > MAX_PASSWORD_BYTES {
                return fail(PDFGEN_ERR_ARG, &format!("the {what} password is {} bytes; the longest allowed is {MAX_PASSWORD_BYTES}", pw.len()));
            }
        }
        match doc.0.set_encryption(Some(Encryption::new(user, owner, Permissions::from_bits(bits)))) {
            Ok(()) => PDFGEN_OK,
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

fn role_result(r: Result<(), Error>) -> i32 {
    match r {
        Ok(()) => PDFGEN_OK,
        Err(e @ Error::BadPdfUa(_)) => fail(PDFGEN_ERR_ARG, &e.to_string()),
        Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
    }
}

/// Makes the most recently added text block a heading of `level` 1 to 6. A rejected role leaves the document
/// unchanged.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_heading_last(doc: *mut PdfgenDoc, level: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let level = match u8::try_from(level) {
            Ok(l) if (1..=6).contains(&l) => l,
            _ => return fail(PDFGEN_ERR_ARG, "heading level must be 1 to 6"),
        };
        role_result(doc.0.heading_last(level))
    })
}

/// Gives the most recently added image or SVG block alternative text. A rejected role leaves the document
/// unchanged.
///
/// # Safety
/// `doc` valid handle; `text` valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_alt_last(doc: *mut PdfgenDoc, text: *const c_char) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let text = tri!(cstr(text));
        role_result(doc.0.alt_last(text))
    })
}

/// Marks the most recently added image, SVG or text block as decorative. A rejected role leaves the document
/// unchanged.
///
/// # Safety
/// `doc` valid handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_artifact_last(doc: *mut PdfgenDoc) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        role_result(doc.0.artifact_last())
    })
}

fn check_width(what: &str, width_pt: f32) -> Result<(), i32> {
    if width_pt.is_finite() && width_pt > 0.0 {
        Ok(())
    } else {
        Err(fail(PDFGEN_ERR_ARG, &format!("{what} width must be positive and finite")))
    }
}

/// `channels`: 3 = 8-bit RGB, 1 = 8-bit gray; `len` must be `w * h * channels`.
///
/// # Safety
/// `doc` valid handle; `data` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_image_raw(
    doc: *mut PdfgenDoc,
    width: u32,
    height: u32,
    channels: u32,
    data: *const u8,
    len: usize,
    width_pt: f32,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_width("image", width_pt));
        let data = tri!(bytes(data, len)).to_vec();
        let img = match channels {
            3 => Image::rgb(width, height, data),
            1 => Image::gray(width, height, data),
            _ => return fail(PDFGEN_ERR_ARG, "channels must be 1 or 3"),
        };
        match img {
            Ok(image) => {
                doc.0.add(Block::Image { image, width: width_pt });
                PDFGEN_OK
            }
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// # Safety
/// `doc` valid handle; `data` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_image_jpeg(doc: *mut PdfgenDoc, data: *const u8, len: usize, width_pt: f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_width("image", width_pt));
        let data = tri!(bytes(data, len)).to_vec();
        match Image::jpeg(data) {
            Ok(image) => {
                doc.0.add(Block::Image { image, width: width_pt });
                PDFGEN_OK
            }
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Adds a PNG, decoded here to 8-bit gray or RGB, `width_pt` points wide. Any colour type and bit depth is
/// accepted. An alpha channel or a `tRNS` chunk becomes a soft mask. A file the core cannot decode, or one whose
/// decoded pixels and mask would pass what `PDFGEN_LIMIT_CONTENT_BYTES` leaves after the image data the document
/// already holds, fails now with `PDFGEN_ERR_CORE` before it is inflated, and the document is unchanged. Nothing
/// keeps a pointer to `data`.
///
/// # Safety
/// `doc` valid handle; `data` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_image_png(doc: *mut PdfgenDoc, data: *const u8, len: usize, width_pt: f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_width("image", width_pt));
        let data = tri!(bytes(data, len));
        match doc.0.add_png(data, width_pt) {
            Ok(()) => PDFGEN_OK,
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Adds an SVG from UTF-8 text (not NUL-terminated), drawn as vector graphics `width_pt` points wide. The text is
/// parsed here, so a document the core rejects fails now with `PDFGEN_ERR_CORE`, the line and feature in the
/// message, and the document is unchanged. So does an SVG that would take the SVGs of the document past the
/// core's document-wide limits (`MAX_DOCUMENT_SVG_ELEMENTS`, `MAX_DOCUMENT_SVG_SEGMENTS`,
/// `MAX_DOCUMENT_SVG_CLIP_SEGMENTS`). Nothing keeps a pointer
/// to `data`.
///
/// # Safety
/// `doc` valid handle; `data` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_svg(doc: *mut PdfgenDoc, data: *const u8, len: usize, width_pt: f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_width("svg", width_pt));
        let data = tri!(bytes(data, len));
        match Svg::parse(data).and_then(|svg| doc.0.try_add_svg(svg, width_pt)) {
            Ok(()) => PDFGEN_OK,
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Parses `html`, UTF-8 text of `len` bytes (not NUL-terminated), and appends its blocks to the document. The
/// subset of HTML and CSS is the one of `Document::add_html` in the core. `flags`: 0 or `PDFGEN_HTML_BOOKMARKS`.
/// A page the core rejects (unsupported markup, a bad CSS value, an SVG or image error, a limit) fails with
/// `PDFGEN_ERR_CORE` and the line and feature in `pdfgen_last_error`. The document is unchanged on every error.
/// Nothing keeps a pointer to `html`.
///
/// # Safety
/// `doc` valid handle; `html` points to `len` readable bytes (NULL only if `len` is 0).
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_html(doc: *mut PdfgenDoc, html: *const u8, len: usize, flags: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_len(html, len));
        if flags & !PDFGEN_HTML_BOOKMARKS != 0 {
            return fail(PDFGEN_ERR_ARG, "unknown html flag");
        }
        // The core checks this too; checking the length first keeps an oversize buffer from being read or scanned.
        if len > HTML_MAX_BYTES {
            return fail(PDFGEN_ERR_CORE, &format!("bad html: line 1: the input is {len} bytes, the limit is {HTML_MAX_BYTES} bytes"));
        }
        let html = tri!(bytes(html, len));
        let html = tri!(std::str::from_utf8(html).map_err(|_| fail(PDFGEN_ERR_UTF8, "html is not valid UTF-8")));
        let mut options = HtmlOptions::default();
        options.bookmarks = flags & PDFGEN_HTML_BOOKMARKS != 0;
        match doc.0.add_html(html, &options) {
            Ok(()) => PDFGEN_OK,
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Creates a table with `ncols` columns of the given widths (points).
/// Returns NULL on error (see `pdfgen_last_error`).
///
/// # Safety
/// `widths` points to `ncols` readable floats.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_table_new(widths: *const f32, ncols: usize, font_size: f32) -> *mut PdfgenTable {
    let r = catch_unwind(AssertUnwindSafe(|| {
        if widths.is_null() || ncols == 0 {
            set_error("table needs at least one column width");
            return ptr::null_mut();
        }
        if ncols > isize::MAX as usize / std::mem::size_of::<f32>() {
            set_error("too many column widths");
            return ptr::null_mut();
        }
        let w = std::slice::from_raw_parts(widths, ncols);
        if !w.iter().all(|x| x.is_finite() && *x > 0.0) || !(font_size.is_finite() && font_size > 0.0) {
            set_error("column widths and font size must be positive and finite");
            return ptr::null_mut();
        }
        Box::into_raw(Box::new(PdfgenTable(Table {
            column_widths: w.to_vec(),
            header: None,
            rows: Vec::new(),
            font_size,
        })))
    }));
    r.unwrap_or_else(|_| {
        set_error("internal panic");
        ptr::null_mut()
    })
}

/// # Safety
/// `t` NULL or a live table handle.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_table_free(t: *mut PdfgenTable) {
    if !t.is_null() {
        drop(Box::from_raw(t));
    }
}

/// The strings of the `n` C strings at `cells`. An `n` that no array of pointers can have is `PDFGEN_ERR_ARG` before
/// anything is read, as `check_len` does for a byte buffer: `cells.add(i)` may not pass `isize::MAX` bytes.
unsafe fn cells(cells: *const *const c_char, n: usize) -> Result<Vec<String>, i32> {
    if cells.is_null() && n != 0 {
        return Err(fail(PDFGEN_ERR_NULL, "null cells pointer"));
    }
    if n > isize::MAX as usize / std::mem::size_of::<*const c_char>() {
        return Err(fail(PDFGEN_ERR_ARG, "the cell count is larger than any array can be"));
    }
    (0..n).map(|i| cstr(*cells.add(i)).map(str::to_owned)).collect()
}

/// # Safety
/// `t` live table; `cells` points to `n` valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_table_set_header(t: *mut PdfgenTable, cells_p: *const *const c_char, n: usize) -> i32 {
    guard(|| {
        let t = tri!(t.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null table")));
        t.0.header = Some(tri!(cells(cells_p, n)));
        PDFGEN_OK
    })
}

/// # Safety
/// `t` live table; `cells` points to `n` valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_table_add_row(t: *mut PdfgenTable, cells_p: *const *const c_char, n: usize) -> i32 {
    guard(|| {
        let t = tri!(t.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null table")));
        t.0.rows.push(tri!(cells(cells_p, n)));
        PDFGEN_OK
    })
}

/// Copies the table into the document; the caller still owns and must free `t`.
///
/// # Safety
/// `doc` and `t` live handles.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_table(doc: *mut PdfgenDoc, t: *const PdfgenTable) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let t = tri!(t.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null table")));
        doc.0.add_table(t.0.clone());
        PDFGEN_OK
    })
}

/// Copies the table into the document, set in an added font for the header and the body. `font` is a code from
/// `pdfgen_doc_add_font` for this document; a built-in code is `PDFGEN_ERR_ARG` (use `pdfgen_doc_add_table`).
/// The caller still owns and must free `t`.
///
/// # Safety
/// `doc` and `t` live handles.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_add_table_with_font(doc: *mut PdfgenDoc, t: *const PdfgenTable, font: i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_mut().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        let t = tri!(t.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null table")));
        match tri!(font_from(doc, font)) {
            FontRef::Custom(id) => {
                doc.0.add_table_with_font(t.0.clone(), id);
                PDFGEN_OK
            }
            FontRef::Standard(_) => fail(PDFGEN_ERR_ARG, "a table in a built-in font is added with pdfgen_doc_add_table"),
        }
    })
}

/// Renders the document. On success `*out_data` points to `*out_len` bytes that
/// must be released with `pdfgen_buffer_free(*out_data, *out_len)`.
/// On any failure (including NULL `doc`/out pointers and caught panics) every
/// non-NULL out pointer is set to NULL / 0 before returning the error code.
///
/// # Safety
/// `doc` live handle or NULL; `out_data` and `out_len` NULL or valid for writes.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_render(doc: *const PdfgenDoc, out_data: *mut *mut u8, out_len: *mut usize) -> i32 {
    if !out_data.is_null() {
        *out_data = ptr::null_mut();
    }
    if !out_len.is_null() {
        *out_len = 0;
    }
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        if out_data.is_null() || out_len.is_null() {
            return fail(PDFGEN_ERR_NULL, "null output pointer");
        }
        match doc.0.render() {
            Ok(v) => {
                let b = v.into_boxed_slice();
                *out_len = b.len();
                *out_data = Box::into_raw(b).cast::<u8>();
                PDFGEN_OK
            }
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// # Safety
/// `data`/`len` exactly as returned by `pdfgen_doc_render`, freed once.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_buffer_free(data: *mut u8, len: usize) {
    if !data.is_null() {
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(data, len)));
    }
}

// ---------------------------------------------------------------------------------------------------------
// Readers: what a caller can ask a document it built, and the text measure.
//
// Conventions shared by every function below:
// - Each rejects a NULL pointer (the document and every out-param) with `PDFGEN_ERR_NULL`.
// - An out-param is written only on success. On any failure it keeps whatever the caller put there (this differs
//   from `pdfgen_doc_render` and `pdfgen_doc_get_limit`, which clear theirs): do not read it after an error.
// - A text value is handed back as a buffer, the way `pdfgen_doc_render` hands back the file: `*out_data` points to
//   `*out_len` bytes to release with `pdfgen_buffer_free(*out_data, *out_len)`. The buffer is the UTF-8 text and a
//   closing NUL, so `*out_len` counts the NUL and the text is a NUL-terminated string. A value that is not set is
//   `*out_data == NULL` and `*out_len == 0`, which is never a set value (a set value is at least 2 bytes).

/// Checks that both out-params of a text reader are writable.
fn check_out_text(out_data: *mut *mut u8, out_len: *mut usize) -> Result<(), i32> {
    if out_data.is_null() || out_len.is_null() {
        return Err(fail(PDFGEN_ERR_NULL, "null output pointer"));
    }
    Ok(())
}

/// Checks that an out-param is writable.
fn check_out<T>(p: *mut T) -> Result<(), i32> {
    if p.is_null() {
        return Err(fail(PDFGEN_ERR_NULL, "null output pointer"));
    }
    Ok(())
}

/// Hands `text` to the caller as a buffer for `pdfgen_buffer_free` (the text and a closing NUL), or NULL and 0 for
/// `None`. `text` has no NUL of its own: every text a reader returns passed a core check that refuses controls.
///
/// # Safety
/// `out_data` and `out_len` writable.
unsafe fn put_text(text: Option<&str>, out_data: *mut *mut u8, out_len: *mut usize) {
    let Some(text) = text else {
        *out_data = ptr::null_mut();
        *out_len = 0;
        return;
    };
    let mut v = Vec::with_capacity(text.len() + 1);
    v.extend_from_slice(text.as_bytes());
    v.push(0);
    let b = v.into_boxed_slice();
    *out_len = b.len();
    *out_data = Box::into_raw(b).cast::<u8>();
}

/// Reads the page size and margins of the document, in points, as set by `pdfgen_doc_set_page` (A4, 50 pt
/// margins by default). All six out-params are written on success.
///
/// # Safety
/// `doc` valid handle; the six out pointers writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_page(
    doc: *const PdfgenDoc,
    out_width: *mut f32,
    out_height: *mut f32,
    out_margin_top: *mut f32,
    out_margin_right: *mut f32,
    out_margin_bottom: *mut f32,
    out_margin_left: *mut f32,
) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_width));
        tri!(check_out(out_height));
        tri!(check_out(out_margin_top));
        tri!(check_out(out_margin_right));
        tri!(check_out(out_margin_bottom));
        tri!(check_out(out_margin_left));
        let p = doc.0.page();
        *out_width = p.width;
        *out_height = p.height;
        *out_margin_top = p.margin_top;
        *out_margin_right = p.margin_right;
        *out_margin_bottom = p.margin_bottom;
        *out_margin_left = p.margin_left;
        PDFGEN_OK
    })
}

/// Reads one metadata field. `field` is a `PDFGEN_META_*` id. A field that is not set is NULL and 0 in the
/// out-params; a text field is returned as set; a date is returned as `YYYY-MM-DDTHH:MM:SS` followed by `Z` (zero
/// offset) or `+HH:MM` / `-HH:MM`, which `pdfgen_doc_set_metadata` accepts back (`+00:00` comes back as `Z`).
///
/// # Safety
/// `doc` valid handle; `out_data` and `out_len` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_metadata(doc: *const PdfgenDoc, field: i32, out_data: *mut *mut u8, out_len: *mut usize) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out_text(out_data, out_len));
        let m = doc.0.metadata();
        let text: Option<Cow<str>> = match field {
            PDFGEN_META_TITLE => m.title.as_deref().map(Cow::Borrowed),
            PDFGEN_META_AUTHOR => m.author.as_deref().map(Cow::Borrowed),
            PDFGEN_META_SUBJECT => m.subject.as_deref().map(Cow::Borrowed),
            PDFGEN_META_KEYWORDS => m.keywords.as_deref().map(Cow::Borrowed),
            PDFGEN_META_CREATOR => m.creator.as_deref().map(Cow::Borrowed),
            PDFGEN_META_PRODUCER => m.producer.as_deref().map(Cow::Borrowed),
            PDFGEN_META_LANGUAGE => m.language.as_deref().map(Cow::Borrowed),
            PDFGEN_META_CREATED => m.created.map(|t| Cow::Owned(t.to_string())),
            PDFGEN_META_MODIFIED => m.modified.map(|t| Cow::Owned(t.to_string())),
            _ => return fail(PDFGEN_ERR_ARG, "unknown metadata field id"),
        };
        put_text(text.as_deref(), out_data, out_len);
        PDFGEN_OK
    })
}

/// Reads the text of one header or footer slot, as set by `pdfgen_doc_set_page_text` (placeholders unexpanded).
/// `slot` is a `PDFGEN_SLOT_*` id. An empty slot is NULL and 0 in the out-params.
///
/// # Safety
/// `doc` valid handle; `out_data` and `out_len` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_page_text(doc: *const PdfgenDoc, slot: i32, out_data: *mut *mut u8, out_len: *mut usize) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out_text(out_data, out_len));
        let hf = doc.0.header_footer();
        let text = match slot {
            PDFGEN_SLOT_HEADER_LEFT => &hf.header.left,
            PDFGEN_SLOT_HEADER_CENTER => &hf.header.center,
            PDFGEN_SLOT_HEADER_RIGHT => &hf.header.right,
            PDFGEN_SLOT_FOOTER_LEFT => &hf.footer.left,
            PDFGEN_SLOT_FOOTER_CENTER => &hf.footer.center,
            PDFGEN_SLOT_FOOTER_RIGHT => &hf.footer.right,
            _ => return fail(PDFGEN_ERR_ARG, "unknown page text slot id"),
        };
        put_text(text.as_deref(), out_data, out_len);
        PDFGEN_OK
    })
}

/// Reads the font and size of the header or the footer. `band` is a `PDFGEN_BAND_*` id. `*out_font` is a built-in
/// code (0 to 3) or the code `pdfgen_doc_add_font` returned for this document.
///
/// # Safety
/// `doc` valid handle; `out_font` and `out_size` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_page_band_style(doc: *const PdfgenDoc, band: i32, out_font: *mut i32, out_size: *mut f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_font));
        tri!(check_out(out_size));
        let hf = doc.0.header_footer();
        let band = match band {
            PDFGEN_BAND_HEADER => &hf.header,
            PDFGEN_BAND_FOOTER => &hf.footer,
            _ => return fail(PDFGEN_ERR_ARG, "unknown band id"),
        };
        let code = match band.font {
            FontRef::Standard(f) => Font::ALL.iter().position(|x| *x == f).map(|i| i as i32),
            FontRef::Custom(id) => doc.1.iter().find(|(_, held)| *held == id).map(|&(c, _)| c),
        };
        let Some(code) = code else {
            return fail(PDFGEN_ERR_CORE, "the band font has no code");
        };
        *out_font = code;
        *out_size = band.size;
        PDFGEN_OK
    })
}

/// Reads what `pdfgen_doc_set_page_numbering` sets: the number `{page}` shows on the first page (default 1) and
/// whether the first page has no header and footer (1, else 0).
///
/// # Safety
/// `doc` valid handle; `out_first_page_number` and `out_skip_first_page` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_page_numbering(doc: *const PdfgenDoc, out_first_page_number: *mut u32, out_skip_first_page: *mut i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_first_page_number));
        tri!(check_out(out_skip_first_page));
        let hf = doc.0.header_footer();
        *out_first_page_number = hf.first_page_number;
        *out_skip_first_page = i32::from(hf.skip_first_page);
        PDFGEN_OK
    })
}

/// Reads the PDF/A level: `PDFGEN_PDFA_OFF` or `PDFGEN_PDFA_4`.
///
/// # Safety
/// `doc` valid handle; `out_level` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_pdfa(doc: *const PdfgenDoc, out_level: *mut i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_level));
        *out_level = match doc.0.pdfa() {
            None => PDFGEN_PDFA_OFF,
            Some(PdfaLevel::A4) => PDFGEN_PDFA_4,
            Some(_) => return fail(PDFGEN_ERR_CORE, "the PDF/A level has no id in this ABI"),
        };
        PDFGEN_OK
    })
}

/// Reads the PDF/UA level: `PDFGEN_PDFUA_OFF` or `PDFGEN_PDFUA_2`.
///
/// # Safety
/// `doc` valid handle; `out_level` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_pdfua(doc: *const PdfgenDoc, out_level: *mut i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_level));
        *out_level = match doc.0.pdfua() {
            None => PDFGEN_PDFUA_OFF,
            Some(PdfuaLevel::Ua2) => PDFGEN_PDFUA_2,
            Some(_) => return fail(PDFGEN_ERR_CORE, "the PDF/UA level has no id in this ABI"),
        };
        PDFGEN_OK
    })
}

/// Reads the encryption level (`PDFGEN_ENCRYPT_OFF` or `PDFGEN_ENCRYPT_AES256`) and the permissions set with
/// `pdfgen_doc_set_encryption`, a sum of `PDFGEN_PERM_*` exactly as it was passed (so with or without
/// `PDFGEN_PERM_ACCESSIBILITY`). With encryption off `*out_permissions` is 0. The passwords are never readable.
///
/// # Safety
/// `doc` valid handle; `out_level` and `out_permissions` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_get_encryption(doc: *const PdfgenDoc, out_level: *mut i32, out_permissions: *mut i32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_level));
        tri!(check_out(out_permissions));
        let (level, permissions) = match doc.0.encryption() {
            None => (PDFGEN_ENCRYPT_OFF, 0),
            Some(e) => match e.level() {
                EncryptionLevel::Aes256 => (PDFGEN_ENCRYPT_AES256, i32::from(e.permissions.bits())),
                _ => return fail(PDFGEN_ERR_CORE, "the encryption level has no id in this ABI"),
            },
        };
        *out_level = level;
        *out_permissions = permissions;
        PDFGEN_OK
    })
}

/// The PostScript name of the font `font` (a built-in code 0 to 3 or a code from `pdfgen_doc_add_font` for this
/// document), as a text buffer. A built-in face gives its base name (`Helvetica`, `Helvetica-Bold`, `Courier`,
/// `Courier-Bold`); an added font gives the name its file declares, restricted to `A-Z a-z 0-9 _ -` and at most 40
/// characters, or `Embedded` if the file has none usable. It is never NULL on success.
///
/// # Safety
/// `doc` valid handle; `out_data` and `out_len` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_font_name(doc: *const PdfgenDoc, font: i32, out_data: *mut *mut u8, out_len: *mut usize) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out_text(out_data, out_len));
        let font = tri!(font_from(doc, font));
        match doc.0.font_name(font) {
            Ok(name) => {
                put_text(Some(name), out_data, out_len);
                PDFGEN_OK
            }
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

/// Width in points of `text` on one line in `font` at `size`: the advance widths added, as `pdfgen_doc_add_text`
/// lays them out, with no wrapping (a newline is just one more character). `font` and `text` are as for
/// `pdfgen_doc_add_text`; `size` must be finite and > 0. In a built-in face each character is measured as the
/// WinAnsi byte it is written as: printable ASCII and U+00A0 to U+00FF as themselves, every other character (a
/// control character, TAB and newline included, U+0080 to U+009F, the euro sign, curly quotes, an em dash, CJK,
/// emoji) as `?`. In an added font each character is the advance of its glyph, glyph 0 if the font has none, and
/// at least 1/1000 em. A result that is not finite (a huge `size`) is `PDFGEN_ERR_ARG`.
///
/// # Safety
/// `doc` valid handle; `text` valid NUL-terminated string; `out_width` writable.
#[no_mangle]
pub unsafe extern "C" fn pdfgen_doc_text_width(doc: *const PdfgenDoc, text: *const c_char, font: i32, size: f32, out_width: *mut f32) -> i32 {
    guard(|| {
        let doc = tri!(doc.as_ref().ok_or_else(|| fail(PDFGEN_ERR_NULL, "null doc")));
        tri!(check_out(out_width));
        let text = tri!(cstr(text));
        let font = tri!(font_from(doc, font));
        if !(size.is_finite() && size > 0.0) {
            return fail(PDFGEN_ERR_ARG, "font size must be positive and finite");
        }
        match doc.0.text_width(font, text, size) {
            Ok(w) if w.is_finite() => {
                *out_width = w;
                PDFGEN_OK
            }
            Ok(_) => fail(PDFGEN_ERR_ARG, "the width of the text is not finite at this size"),
            Err(e) => fail(PDFGEN_ERR_CORE, &e.to_string()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_code_counter_wraps_past_i32_max_to_the_first_added_code() {
        let counter = AtomicI32::new(i32::MAX - 1);
        let got: Vec<i32> = (0..4).map(|_| next_font_code(&counter)).collect();
        // `i32::MAX` is a valid code; after it comes 4, never a built-in code (0 to 3) and never a negative.
        assert_eq!(got, [i32::MAX - 1, i32::MAX, FIRST_FONT_CODE, FIRST_FONT_CODE + 1]);
    }

    #[test]
    fn a_code_the_document_already_holds_is_skipped() {
        let counter = AtomicI32::new(FIRST_FONT_CODE);
        let held = [(FIRST_FONT_CODE, ()), (FIRST_FONT_CODE + 1, ())];
        assert_eq!(font_code_for(&counter, &held), FIRST_FONT_CODE + 2);
        // The skipped codes were used up, not given back.
        assert_eq!(next_font_code(&counter), FIRST_FONT_CODE + 3);
        // Across the wrap: the document holds the first code after it.
        let counter = AtomicI32::new(i32::MAX);
        let held = [(i32::MAX, ()), (FIRST_FONT_CODE, ())];
        assert_eq!(font_code_for(&counter, &held), FIRST_FONT_CODE + 1);
    }
}
