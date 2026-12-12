/*
 * pdfgen.h - C API of libpdfgen_ffi (Rust crate `ffi`, source: ffi/src/lib.rs).
 *
 * Hand-written, not generated. tools/abi-check.py compares every declaration and error code below with
 * ffi/src/lib.rs, and ffi/tests/c_header.rs compiles this file as C99 and as C++17 and runs a program
 * against the built library.
 *
 * Conventions
 *  - Handles are opaque. Free each with its matching *_free function; passing NULL to a *_free
 *    function does nothing.
 *  - Functions returning int32_t return PDFGEN_OK (0) on success and a negative PDFGEN_ERR_* code on
 *    failure. The message for the failure is available from pdfgen_last_error().
 *  - Strings are NUL-terminated UTF-8.
 *  - A document or table must not be used from several threads at once. The error message is kept per
 *    thread, so call pdfgen_last_error() on the thread that made the failing call.
 *  - Panics never cross this boundary; they are reported as PDFGEN_ERR_PANIC.
 *
 * Not tested: Windows and macOS. Nothing here is platform specific, but the library has only been
 * built and run on Linux.
 */
#ifndef PDFGEN_H
#define PDFGEN_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Return codes. */
#define PDFGEN_OK 0
#define PDFGEN_ERR_NULL (-1)  /* a required pointer argument was NULL */
#define PDFGEN_ERR_UTF8 (-2)  /* a string argument is not valid UTF-8 */
#define PDFGEN_ERR_ARG (-3)   /* an argument is out of range, e.g. a bad font code or non-positive size */
#define PDFGEN_ERR_CORE (-4)  /* the PDF engine rejected the input; see pdfgen_last_error() */
#define PDFGEN_ERR_PANIC (-5) /* internal panic, caught at the boundary */

/* Font codes for pdfgen_doc_add_text(): the twelve built-in PDF base fonts (WinAnsi encoding), in the order of
 * `Font::ALL` in the core. Codes 12 and above come from pdfgen_doc_add_font() and are valid for that document
 * only. */
#define PDFGEN_FONT_HELVETICA 0
#define PDFGEN_FONT_HELVETICA_BOLD 1
#define PDFGEN_FONT_COURIER 2
#define PDFGEN_FONT_COURIER_BOLD 3
#define PDFGEN_FONT_HELVETICA_OBLIQUE 4
#define PDFGEN_FONT_HELVETICA_BOLD_OBLIQUE 5
#define PDFGEN_FONT_COURIER_OBLIQUE 6
#define PDFGEN_FONT_COURIER_BOLD_OBLIQUE 7
#define PDFGEN_FONT_TIMES_ROMAN 8
#define PDFGEN_FONT_TIMES_BOLD 9
#define PDFGEN_FONT_TIMES_ITALIC 10
#define PDFGEN_FONT_TIMES_BOLD_ITALIC 11

/* Limit ids for pdfgen_doc_set_limit() and pdfgen_doc_get_limit(). Each document has its own limits. The
 * value of a limit may be anything from its lowest value up to its default, which is also its highest: the default and the
 * lowest value accepted are
 *   PDFGEN_LIMIT_PAGES            pages rendered                    10000   (1 to 10000)
 *   PDFGEN_LIMIT_CONTENT_BYTES    bytes of uncompressed page content, image data and font files used
 *                                                                   268435456 (1 to 256 MiB)
 *   PDFGEN_LIMIT_COLUMNS          columns of a table                256     (1 to 256)
 *   PDFGEN_LIMIT_FONTS            fonts added to the document        64     (0 to 64)
 *   PDFGEN_LIMIT_FONT_FILE_BYTES  size of one font file         16777216  (1 to 16 MiB) */
#define PDFGEN_LIMIT_PAGES 0
#define PDFGEN_LIMIT_CONTENT_BYTES 1
#define PDFGEN_LIMIT_COLUMNS 2
#define PDFGEN_LIMIT_FONTS 3
#define PDFGEN_LIMIT_FONT_FILE_BYTES 4

typedef struct PdfgenDoc PdfgenDoc;     /* a document being built */
typedef struct PdfgenTable PdfgenTable; /* a table being built */

/* Message for the last failure on the calling thread. Never NULL; empty if nothing has failed on this
 * thread. Do not free. Valid until the next pdfgen call on the same thread. */
const char *pdfgen_last_error(void);

/* Library version, e.g. "0.1.0". Static; do not free. */
const char *pdfgen_version(void);

/* Creates an empty document. Release it with pdfgen_doc_free(). */
PdfgenDoc *pdfgen_doc_new(void);

/* Frees a document. doc may be NULL. */
void pdfgen_doc_free(PdfgenDoc *doc);

/* Adds wrapped text. font is a PDFGEN_FONT_* code or a code from pdfgen_doc_add_font() for this same
 * document; size is in points and must be finite and > 0.
 * A size below 1, or above the text height / 1.2 (618.33 on the default page, and never above 1000: one line
 * as tall as the page's text area), is
 * accepted here but makes pdfgen_doc_render() fail with PDFGEN_ERR_CORE.
 * Errors: NULL doc or text (PDFGEN_ERR_NULL), invalid UTF-8 (PDFGEN_ERR_UTF8), bad font or size
 * (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_add_text(PdfgenDoc *doc, const char *text, int32_t font, float size);

/* Adds a TrueType font (a single font with glyf outlines; not CFF/OpenType, a collection or a variable
 * font). The bytes are copied during the call and must not change while it runs. On success *out_font is a
 * font code, 4 or more, to pass to pdfgen_doc_add_text() on this document; codes are unique in the process,
 * so a code from another document is rejected there with PDFGEN_ERR_ARG. On failure *out_font is -1,
 * including when doc is NULL. Only the glyphs the document uses are
 * embedded, and a font no text uses is not written. A character the font has no glyph for is drawn as the
 * font's glyph 0. There is no text shaping (no kerning, ligatures, bidirectional text or complex scripts).
 * Limits: a font file of at most PDFGEN_LIMIT_FONT_FILE_BYTES, at most PDFGEN_LIMIT_FONTS fonts per
 * document, font files of one document at most PDFGEN_LIMIT_CONTENT_BYTES together (defaults 16 MiB, 64
 * fonts, 256 MiB; see pdfgen_doc_set_limit()). The caller is responsible for the font's licence; a font whose OS/2 fsType forbids
 * embedding, subsetting or outlines is rejected.
 * Errors: NULL doc or out_font, or NULL data with len > 0 (PDFGEN_ERR_NULL); a file that is not a usable
 * font, or a limit passed (PDFGEN_ERR_CORE, message in pdfgen_last_error()). data may be NULL only if len
 * is 0, which is not a font and gives PDFGEN_ERR_CORE. */
int32_t pdfgen_doc_add_font(PdfgenDoc *doc, const uint8_t *data, size_t len, int32_t *out_font);

/* Sets one limit of the document. limit is a PDFGEN_LIMIT_* id, value the new limit. Call it before
 * pdfgen_doc_add_font() and pdfgen_doc_add_image_png(): the font limits and the content-bytes limit apply
 * when a font is added, and the content-bytes limit when a PNG is added; pages, columns and content bytes
 * apply when the document is rendered, where exceeding one makes pdfgen_doc_render() fail with
 * PDFGEN_ERR_CORE.
 * Errors: NULL doc (PDFGEN_ERR_NULL); an unknown limit id, a value outside the range listed above, or fonts
 * already added that do not fit the new value (PDFGEN_ERR_ARG; the old limit stays and the message is in
 * pdfgen_last_error()). */
int32_t pdfgen_doc_set_limit(PdfgenDoc *doc, int32_t limit, size_t value);

/* Reads one limit. On success *out_value is the limit; on failure it is 0.
 * Errors: NULL doc or out_value (PDFGEN_ERR_NULL); an unknown limit id (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_get_limit(const PdfgenDoc *doc, int32_t limit, size_t *out_value);

/* Metadata field ids for pdfgen_doc_set_metadata(). Each document has its own metadata; nothing is set by
 * default and nothing comes from the clock or the environment.
 *   PDFGEN_META_TITLE .. PDFGEN_META_PRODUCER  text, 1 to 65536 bytes of UTF-8, no Unicode control characters
 *                                               (C0, DEL and C1) except TAB, LF and CR, no U+FFFE or U+FFFF
 *   PDFGEN_META_LANGUAGE                        BCP 47 tag such as "en" or "en-GB" (shape only, 35 characters
 *                                               at most)
 *   PDFGEN_META_CREATED, PDFGEN_META_MODIFIED   ISO 8601 date and time, no fraction:
 *                                               "2026-11-29T14:45:26+08:00" or "2026-11-29T06:45:26Z" */
#define PDFGEN_META_TITLE    0
#define PDFGEN_META_AUTHOR   1
#define PDFGEN_META_SUBJECT  2
#define PDFGEN_META_KEYWORDS 3
#define PDFGEN_META_CREATOR  4
#define PDFGEN_META_PRODUCER 5
#define PDFGEN_META_LANGUAGE 6
#define PDFGEN_META_CREATED  7
#define PDFGEN_META_MODIFIED 8

/* Sets or clears one metadata field. field is a PDFGEN_META_* id; value is NUL-terminated UTF-8, and NULL or ""
 * clears the field. pdfgen_doc_render() writes the fields to an XMP metadata stream (plus an /Info dictionary
 * with the two dates and a catalog /Lang); a document with no metadata renders as before.
 * Errors: NULL doc (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); an unknown field id, a value the
 * rules above reject or a bad date (PDFGEN_ERR_ARG; the old value stays and the message is in
 * pdfgen_last_error()). */
int32_t pdfgen_doc_set_metadata(PdfgenDoc *doc, int32_t field, const char *value);

/* Slot ids for pdfgen_doc_set_page_text(): up to three one-line texts in a header band (at the top, baseline
 * 30 pt from the top edge) and three in a footer band (baseline 30 pt from the bottom edge). Left text starts
 * at the left margin, right text ends at the right margin, centre text is centred between the margins. With the
 * default page that is x = 50, x = 545 and x = 297.5. Nothing is set by default. */
#define PDFGEN_SLOT_HEADER_LEFT   0
#define PDFGEN_SLOT_HEADER_CENTER 1
#define PDFGEN_SLOT_HEADER_RIGHT  2
#define PDFGEN_SLOT_FOOTER_LEFT   3
#define PDFGEN_SLOT_FOOTER_CENTER 4
#define PDFGEN_SLOT_FOOTER_RIGHT  5

/* Band ids for pdfgen_doc_set_page_band_style(). */
#define PDFGEN_BAND_HEADER 0
#define PDFGEN_BAND_FOOTER 1

/* Sets or clears the text of one slot. slot is a PDFGEN_SLOT_* id; text is NUL-terminated UTF-8, and NULL or ""
 * clears the slot. A text is at most 1024 bytes, has no control character (C0, DEL, C1) except TAB (drawn as a
 * space), and may hold {page} (the page number), {pages} (the number of the last page: first page number plus
 * the page count minus 1), {{ and }} (a literal { and }); any other { or } is rejected. A document whose
 * slots are all empty renders as before. pdfgen_doc_render() fails with PDFGEN_ERR_CORE if the slots of a
 * band overlap on some page or one is wider than the text area (495 pt on the default page).
 * Errors: NULL doc (PDFGEN_ERR_NULL); an unknown slot id (PDFGEN_ERR_ARG); invalid UTF-8 (PDFGEN_ERR_UTF8); a
 * text the rules above reject (PDFGEN_ERR_ARG; the old text stays and the message is in
 * pdfgen_last_error()). */
int32_t pdfgen_doc_set_page_text(PdfgenDoc *doc, int32_t slot, const char *text);

/* Sets the font and size of one band (default Helvetica, 9 pt). band is a PDFGEN_BAND_* id; font is 0 to 3 or
 * a code from pdfgen_doc_add_font() for this document, as for pdfgen_doc_add_text(); size is 1 to 20 points.
 * Errors: NULL doc (PDFGEN_ERR_NULL); an unknown band id, an unknown font code or a size outside 1 to 20 or
 * NaN (PDFGEN_ERR_ARG; the old style stays). */
int32_t pdfgen_doc_set_page_band_style(PdfgenDoc *doc, int32_t band, int32_t font, float size);

/* Sets the number {page} shows on the first page (default 1, at most 1000000) and, if skip_first_page is
 * nonzero, leaves the first page without header and footer (its number still counts).
 * Errors: NULL doc (PDFGEN_ERR_NULL); a first_page_number above 1000000 (PDFGEN_ERR_ARG; the old values
 * stay). */
int32_t pdfgen_doc_set_page_numbering(PdfgenDoc *doc, uint32_t first_page_number, int32_t skip_first_page);

/* Sets the page size and the four margins of every page, in points (1/72 inch). The default is A4 (595 x 842)
 * with 50 pt on every side. width and height are 72 to 14400; a margin is 0 or more; the text area (the page
 * less its margins) must stay at least 36 pt wide and 36 pt tall. Text, tables, images, SVGs and form fields
 * are laid out inside the text area. Call it before pdfgen_doc_add_html(), which sizes tables and pictures to
 * the text width of the page when the HTML is added. A note icon is drawn in the left margin and stays on the
 * page, over the text, when that margin is under 25 pt. Header and footer baselines stay 30 pt from the page
 * edge whatever the margins.
 * Errors: NULL doc (PDFGEN_ERR_NULL); a value outside the ranges above or NaN (PDFGEN_ERR_ARG; the old page
 * stays and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_set_page(PdfgenDoc *doc, float width, float height, float margin_top, float margin_right, float margin_bottom, float margin_left);

/* Link kinds for pdfgen_doc_link_last(). */
#define PDFGEN_LINK_URI    0
#define PDFGEN_LINK_ANCHOR 1

/* PDF/A levels for pdfgen_doc_set_pdfa(). */
#define PDFGEN_PDFA_OFF 0
#define PDFGEN_PDFA_4   4

/* Sets the PDF/A level pdfgen_doc_render() conforms to: PDFGEN_PDFA_OFF (the default, an ordinary PDF 2.0
 * file) or PDFGEN_PDFA_4 (PDF/A-4, ISO 19005-4, base level). A PDF/A file has an XMP stream with the PDF/A
 * identification (even with no metadata), no Info dictionary (the dates are in the XMP), an sRGB output
 * intent, the Print flag on link annotations, and none of the four built-in fonts, which PDF/A requires to be
 * embedded and this library does not embed. So every piece of text needs an added font (pdfgen_doc_add_font()),
 * and a table needs pdfgen_doc_add_table_with_font(). pdfgen_doc_render() fails with PDFGEN_ERR_CORE, the block
 * (its zero-based position among the blocks added, and its kind) or the band in pdfgen_last_error(), for text
 * or a table in a built-in face, a header or footer with text in a built-in face, an SVG with text, or a
 * character the added font has no glyph for (including the digits of {page}). Set the language with
 * pdfgen_doc_set_metadata(): PDF/A-4 recommends it. A document that never calls this renders as before.
 * Errors: NULL doc (PDFGEN_ERR_NULL); a level other than 0 or 4 (PDFGEN_ERR_ARG; the level stays). */
int32_t pdfgen_doc_set_pdfa(PdfgenDoc *doc, int32_t level);

/* Names the place of the next content (the top of its first line, a table's first row or an image) so a link
 * can point at it. Add it before the block it names. name is 1 to 64 bytes of A-Z a-z 0-9 . _ -, unique in the
 * document. The name is checked by pdfgen_doc_render(), which fails with PDFGEN_ERR_CORE for a bad or repeated
 * name.
 * Errors: NULL doc or name (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8). */
int32_t pdfgen_doc_add_anchor(PdfgenDoc *doc, const char *name);

/* Adds a bookmark, an entry of the outline a viewer shows, for the place of the next content. level is 1 to
 * 8: the first bookmark is level 1 and each next one is at most one deeper than the one before. title is
 * 1 to 1024 bytes of UTF-8 without control characters other than TAB, LF and CR. The title and the level order
 * are checked by pdfgen_doc_render(), which fails with PDFGEN_ERR_CORE.
 * Errors: NULL doc or title (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); a level outside 1 to 8
 * (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_add_bookmark(PdfgenDoc *doc, const char *title, int32_t level);

/* Makes the most recently added text, image or SVG block a link: all of it is clickable. kind is a PDFGEN_LINK_*
 * id. For PDFGEN_LINK_URI, target is 1 to 2048 bytes of printable ASCII (percent-encode a space or a
 * non-ASCII character) with the scheme http, https or mailto. For PDFGEN_LINK_ANCHOR it is the name of an
 * anchor, added before or after the block; pdfgen_doc_render() fails with PDFGEN_ERR_CORE if there is none.
 * Errors: NULL doc or target (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); an unknown kind, a rejected
 * target, no block, a last block that is not text, an image or an SVG, or one that is already a link (PDFGEN_ERR_ARG;
 * the document is unchanged and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_link_last(PdfgenDoc *doc, int32_t kind, const char *target);

/* PDF/UA levels for pdfgen_doc_set_pdfua(). */
#define PDFGEN_PDFUA_OFF 0
#define PDFGEN_PDFUA_2   2

/* Sets the PDF/UA level pdfgen_doc_render() conforms to: PDFGEN_PDFUA_OFF (the default, an ordinary file) or
 * PDFGEN_PDFUA_2 (PDF/UA-2, ISO 14289-2: a tagged file with a structure tree, marked content, the document
 * title and language, and the PDF/UA identification in the XMP). pdfgen_doc_render() fails with
 * PDFGEN_ERR_CORE, naming the block in pdfgen_last_error(), for text, a table or a header or footer in a
 * built-in face (add a font with pdfgen_doc_add_font()), a missing title or language
 * (pdfgen_doc_set_metadata()), an image or SVG with neither alternative text nor pdfgen_doc_artifact_last(),
 * a heading level that skips (the first heading is 1), or a link on an image with no alternative text. The
 * roles below are accepted whether or not PDF/UA is on, and ignored when it is off. Combines with PDF/A.
 * Errors: NULL doc (PDFGEN_ERR_NULL); a level other than 0 or 2 (PDFGEN_ERR_ARG; the level stays). */
int32_t pdfgen_doc_set_pdfua(PdfgenDoc *doc, int32_t level);

/* Encryption levels for pdfgen_doc_set_encryption(). */
#define PDFGEN_ENCRYPT_OFF    0
#define PDFGEN_ENCRYPT_AES256 1

/* Permission flags for pdfgen_doc_set_encryption(), added together. Each is a bit of the /P entry of the file
 * (the bit number counts from 1). They bind a reader that opened the file with the user password; the owner
 * password opens it with every right. PDFGEN_PERM_ACCESSIBILITY is the exception: it has NO effect. PDF 2.0
 * deprecates bit 10 and requires every file to set it, so it is always granted, and a permissions value with and
 * without it gives the same file. The permissions are "restricted" when any of the other seven flags is missing. */
#define PDFGEN_PERM_PRINT         1   /* P bit 3: print */
#define PDFGEN_PERM_MODIFY        2   /* P bit 4: change the content */
#define PDFGEN_PERM_COPY          4   /* P bit 5: copy or extract text and graphics */
#define PDFGEN_PERM_ANNOTATE      8   /* P bit 6: add or change annotations */
#define PDFGEN_PERM_FILL_FORMS    16  /* P bit 9: fill in form fields */
#define PDFGEN_PERM_ACCESSIBILITY 32  /* P bit 10: always set whatever is passed; no effect */
#define PDFGEN_PERM_ASSEMBLE      64  /* P bit 11: insert, rotate or delete pages */
#define PDFGEN_PERM_PRINT_HQ      128 /* P bit 12: print a faithful copy (with PDFGEN_PERM_PRINT) */
#define PDFGEN_PERM_ALL           255

/* Encrypts the file pdfgen_doc_render() writes: PDFGEN_ENCRYPT_AES256 (AES-256 in CBC mode, the standard security
 * handler of ISO 32000-2, revision 6; every string and stream is encrypted, with a fresh random IV each) or
 * PDFGEN_ENCRYPT_OFF (the default; the file is not encrypted, and user_password, owner_password and permissions
 * are ignored and not read). user_password opens the file with the rights of permissions; NULL is the empty
 * password, which anyone can use (the restrictions still apply). owner_password opens it with every right; NULL
 * means the same as the user password. permissions is a sum of the PDFGEN_PERM_* flags, 0 to 255. A password is
 * UTF-8 of at most 127 bytes with no control character, and ends at its first NUL like every string of this ABI. It
 * is used as its bytes: full SASLprep is not implemented, so use printable ASCII for a password that must open in
 * every reader.
 *
 * A file that protects nothing is refused (PDFGEN_ERR_CORE, the reason in pdfgen_last_error(), never a password):
 *  - the user password is empty and the permissions are not restricted: anyone could open the file with every right;
 *  - the permissions are restricted and the owner password is empty (NULL) or equal to the user password: whoever
 *    opens the file as the user is also the owner, so the restrictions bind nobody. This includes both empty.
 * An empty user password with a different, non-empty owner password and restricted permissions is valid: anyone can
 * open the file, only the owner can change or copy it.
 *
 * pdfgen_doc_render() fails with PDFGEN_ERR_CORE for a PDF/A document (PDF/A forbids encryption). A PDF/UA document
 * is fine with any permissions. Each render draws a new key, new salts and new IVs from the operating system, so two
 * renders of one document differ. A document that never calls this renders as before.
 * Errors: NULL doc (PDFGEN_ERR_NULL); a password that is not UTF-8 (PDFGEN_ERR_UTF8); a level other than 0 or 1, a
 * permissions value outside 0 to 255 or a password over 127 bytes (PDFGEN_ERR_ARG); a control character (C0, DEL or
 * C1) in a password, or either refusal above (PDFGEN_ERR_CORE). On any error the document keeps its previous
 * settings. */
int32_t pdfgen_doc_set_encryption(PdfgenDoc *doc, int32_t level, const char *user_password, const char *owner_password,
                                  int32_t permissions);

/* Makes the most recently added text block a heading of level 1 to 6 (default: a paragraph).
 * Errors: NULL doc (PDFGEN_ERR_NULL); a level outside 1 to 6, no block, a last block that is not text, or one
 * that already has a role (PDFGEN_ERR_ARG; the document is unchanged and the message is in
 * pdfgen_last_error()). */
int32_t pdfgen_doc_heading_last(PdfgenDoc *doc, int32_t level);

/* Gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8 without control
 * characters other than TAB, LF and CR.
 * Errors: NULL doc or text (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); a rejected text, no block, a last
 * block that is not an image or an SVG, or one that already has a role (PDFGEN_ERR_ARG; the document is
 * unchanged and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_alt_last(PdfgenDoc *doc, const char *text);

/* Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by assistive
 * technology.
 * Errors: NULL doc (PDFGEN_ERR_NULL); no block, a last block that is not an image, an SVG or text, or one that
 * already has a role (PDFGEN_ERR_ARG; the document is unchanged and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_artifact_last(PdfgenDoc *doc);

/* Annotation kinds for pdfgen_doc_annotate_last(). */
#define PDFGEN_ANNOT_HIGHLIGHT 0
#define PDFGEN_ANNOT_UNDERLINE 1
#define PDFGEN_ANNOT_STRIKEOUT 2
#define PDFGEN_ANNOT_NOTE      3

/* Adds an annotation to the most recently added block. A highlight, underline or strike-out marks every line of
 * a text block; a note (a sticky-note icon in the left margin) goes on a text, image or SVG block. contents is
 * the annotation's text: 1 to 4096 bytes of UTF-8. A block carries at most 8 annotations, one of each kind;
 * annotations combine with a link on the same block.
 * Errors: NULL doc or contents (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); an unknown kind, a rejected
 * text, no block, a last block the kind does not apply to, or a repeated kind (PDFGEN_ERR_ARG; the document is
 * unchanged and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_annotate_last(PdfgenDoc *doc, int32_t kind, const char *contents);

/* Flags for the form field functions below. */
#define PDFGEN_FIELD_FLAG_REQUIRED  1
#define PDFGEN_FIELD_FLAG_READONLY  2
#define PDFGEN_FIELD_FLAG_MULTILINE 4 /* text fields only */
#define PDFGEN_FIELD_FLAG_MULTISELECT 8 /* list boxes only */

/* Actions of a push button, for pdfgen_doc_add_push_button(). */
#define PDFGEN_BUTTON_NONE   0
#define PDFGEN_BUTTON_SUBMIT 1
#define PDFGEN_BUTTON_RESET  2
#define PDFGEN_BUTTON_URI    3

/* The functions below add an interactive form field as a block at the left margin, laid out like an image
 * (moved to a new page if it does not fit). A document with a field has an /AcroForm. width_pt and height_pt
 * (size_pt for a check box and a radio button, a square) must be finite and > 0, flags only the flags above
 * (PDFGEN_ERR_ARG otherwise, and the document is unchanged). Every other rule is checked by pdfgen_doc_render(),
 * which fails with PDFGEN_ERR_CORE and the field in pdfgen_last_error(): a name of 1 to 128 printable ASCII
 * bytes without '.', unique in the document; a text value of at most 65536 bytes with no control character but
 * TAB, LF and CR (LF and CR only in a multiline field); a tooltip of 1 to 256 bytes; any field but a check box or
 * radio button 8 to 495 pt wide and 8 to 700 pt high (and at most the text width and height of the page), a check box or radio button 8 to 100 pt (same bound); a drop-down or list box with 1 to 256
 * options of 1 to 256 bytes each and selected in range (a list box: no index repeated, one at most without MULTISELECT); a radio group of at most 64 buttons, each with its own
 * export value (1 to 64 printable ASCII bytes without '/'), at most one selected. In PDF/UA mode every field
 * needs a tooltip and a text field, drop-down, list box or push button is refused (their text is drawn in the
 * unembedded Helvetica); a signature field and a check box or radio button are allowed; in PDF/A mode every field is refused.
 * A NULL value or tooltip means none. A field cannot be linked or annotated or given a PDF/UA role; an anchor or bookmark added before it resolves to its top.
 * Errors common to all of them: NULL doc or a required string (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8). */

/* Adds a text field holding value (NULL: empty). */
int32_t pdfgen_doc_add_text_field(PdfgenDoc *doc, const char *name, const char *value, float width_pt, float height_pt,
                                  int32_t flags, const char *tooltip);

/* Adds a check box, ticked if checked is nonzero. */
int32_t pdfgen_doc_add_checkbox(PdfgenDoc *doc, const char *name, int32_t checked, float size_pt, int32_t flags,
                                const char *tooltip);

/* Adds one radio button of the group (the name of the field), whose value is export_value when this button is
 * on; selected nonzero turns it on. The buttons of a group are added one after the other, with the same group. */
int32_t pdfgen_doc_add_radio(PdfgenDoc *doc, const char *group, const char *export_value, int32_t selected,
                             float size_pt, int32_t flags, const char *tooltip);

/* Adds a drop-down of the n option strings in options (NULL only if n is 0); selected is the index of the
 * chosen option, or -1 for none (any other negative value is PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_add_dropdown(PdfgenDoc *doc, const char *name, const char *const *options, size_t n,
                                int32_t selected, float width_pt, float height_pt, int32_t flags,
                                const char *tooltip);

/* Adds a list box of the n option strings in options (NULL only if n is 0), the same options as a drop-down.
 * selected points to n_selected option indexes (NULL only if n_selected is 0): none, one, or several with
 * PDFGEN_FIELD_FLAG_MULTISELECT (a negative index is PDFGEN_ERR_ARG; an index past the options, a repeated index,
 * or several indexes without MULTISELECT fail pdfgen_doc_render()). The widget shows as many options from the first
 * as its height fits (12 pt type, 14 pt rows), the selected ones highlighted. PDFGEN_FIELD_FLAG_MULTISELECT on any
 * other field is PDFGEN_ERR_ARG, as is MULTILINE on a list box; the document is unchanged on every error. */
int32_t pdfgen_doc_add_listbox(PdfgenDoc *doc, const char *name, const char *const *options, size_t n,
                               const int32_t *selected, size_t n_selected, float width_pt, float height_pt,
                               int32_t flags, const char *tooltip);

/* Adds a push button with the caption (1 to 128 bytes of UTF-8, no control character, not blank; drawn in
 * Helvetica, so a character outside WinAnsi shows as '?'). action is a PDFGEN_BUTTON_* id: NONE does nothing;
 * SUBMIT sends the values of the form in HTML form encoding to target, an http or https address; RESET resets the
 * form (no target); URI opens target, checked like a link address (1 to 2048 printable ASCII bytes, scheme http, https
 * or mailto). target must be NULL for NONE and RESET (PDFGEN_ERR_ARG otherwise) and not NULL for SUBMIT and URI
 * (PDFGEN_ERR_NULL); an unknown action is PDFGEN_ERR_ARG. A bad address or caption fails pdfgen_doc_render(). No
 * script action can be made: nothing in the library writes JavaScript. */
int32_t pdfgen_doc_add_push_button(PdfgenDoc *doc, const char *name, const char *caption, int32_t action,
                                   const char *target, float width_pt, float height_pt, int32_t flags,
                                   const char *tooltip);

/* Adds an unsigned signature field (a dashed empty box, no value, no /SigFlags): the placeholder that a viewer or
 * an external signing tool (Acrobat, pyHanko, LibreOffice) fills in. */
int32_t pdfgen_doc_add_signature_field(PdfgenDoc *doc, const char *name, float width_pt, float height_pt,
                                       int32_t flags, const char *tooltip);

/* Starts a new page. */
int32_t pdfgen_doc_add_page_break(PdfgenDoc *doc);

/* Adds an image from raw 8-bit pixels. channels is 3 (RGB) or 1 (gray); len must equal
 * width * height * channels, otherwise PDFGEN_ERR_CORE. width_pt is the drawn width in points and must
 * be finite and > 0; the height follows the aspect ratio. The data is copied. data may be NULL only if
 * len is 0. */
int32_t pdfgen_doc_add_image_raw(PdfgenDoc *doc, uint32_t width, uint32_t height, uint32_t channels,
                                 const uint8_t *data, size_t len, float width_pt);

/* Adds a JPEG, embedded without re-encoding. A file that is not a JPEG the engine can read gives
 * PDFGEN_ERR_CORE. The data is copied. */
int32_t pdfgen_doc_add_image_jpeg(PdfgenDoc *doc, const uint8_t *data, size_t len, float width_pt);

/* Adds a PNG, width_pt points wide (finite and > 0; the height follows the aspect ratio). Any colour type and
 * bit depth is accepted, Adam7 interlacing included; the pixels are decoded here to 8-bit gray or RGB and
 * compressed again. An alpha channel or a tRNS chunk becomes a soft mask, and an image that turns out opaque
 * has none. Gamma, colour profile and animation chunks are ignored. A file that is not a PNG the engine can
 * read (an unknown critical chunk included), is over 100 million pixels, would decode to more than 256 MiB
 * (its scanline data, or its pixels and mask together), or would decode to more than PDFGEN_LIMIT_CONTENT_BYTES
 * leaves after the image data the document already holds, gives PDFGEN_ERR_CORE with the reason in
 * pdfgen_last_error(), and the document is unchanged; the last two are refused from the header, before the
 * data is inflated. Errors: NULL doc, or NULL data with len above 0
 * (PDFGEN_ERR_NULL); width_pt not finite and > 0 (PDFGEN_ERR_ARG). The data is copied. */
int32_t pdfgen_doc_add_image_png(PdfgenDoc *doc, const uint8_t *data, size_t len, float width_pt);

/* Adds an SVG as vector graphics, width_pt points wide (finite and > 0; the height follows the SVG's aspect
 * ratio, and a block wider than the text area is scaled down). data is UTF-8 SVG text of len bytes, not
 * NUL-terminated; data may be NULL only if len is 0. It is parsed here and copied: nothing keeps the pointer.
 * Only a documented subset of SVG 1.1 is accepted (see the README): anything else, malformed XML, or a document
 * over the limits (8 MiB, 32 levels, 100000 elements, 1000000 path segments), or one that would take all the SVGs
 * of the document past 1000000 elements, 10000000 path segments or 2000000 clip-path segments together, gives
 * PDFGEN_ERR_CORE with the reason in pdfgen_last_error() (the line and the feature for a bad SVG, the total for
 * the document-wide limits), and the document is unchanged. Errors: NULL doc, or NULL data
 * with len above 0 (PDFGEN_ERR_NULL); width_pt not finite and > 0 (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_add_svg(PdfgenDoc *doc, const uint8_t *data, size_t len, float width_pt);

/* Flags for pdfgen_doc_add_html(). */
#define PDFGEN_HTML_BOOKMARKS 1 /* add a bookmark for each heading h1 to h6 */

/* Gives a font added with pdfgen_doc_add_font() a name that the CSS font-family of pdfgen_doc_add_html() can
 * use: 1 to 64 bytes of UTF-8 with no control character, comma, quote or backslash; names compare without regard
 * to ASCII case or to runs of white space. A regular and a bold face of one family are two names, "Name" and
 * "Name Bold". The built-in faces are named by the engine (Helvetica, Arial, sans-serif, Courier, monospace; a
 * name given here takes precedence). At most 256 names per document.
 * Errors: NULL doc or name (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); a built-in font code (0 to 3), a
 * code that is not one of this document's added fonts, a bad name, or a name already taken or one too many
 * (PDFGEN_ERR_ARG; the document is unchanged and the message is in pdfgen_last_error()). */
int32_t pdfgen_doc_name_font(PdfgenDoc *doc, const char *name, int32_t font);

/* Parses a page or fragment of HTML and appends its blocks to the document, in order. html is UTF-8 text of len
 * bytes, not NUL-terminated, at most 16 MiB (16777216 bytes); it may be NULL only if len is 0. flags is 0 or
 * PDFGEN_HTML_BOOKMARKS. Only a documented subset of HTML and CSS is accepted (see the README): headings,
 * paragraphs, line breaks, lists, rules, tables, data: JPEG, PNG and SVG images, inline svg, links, anchors, form
 * controls and page breaks; everything else (an element, an attribute, a CSS property or value, an unclosed
 * tag) is rejected by name and line. Nothing is read from files or the network. The title and html lang fill the
 * metadata title and language if the document has none. The text is parsed here and copied: nothing keeps the
 * pointer. The page is all or nothing, and the blocks are then checked by pdfgen_doc_render() like any others.
 * Errors: NULL doc, or NULL html with len above 0 (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); flag bits
 * other than PDFGEN_HTML_BOOKMARKS (PDFGEN_ERR_ARG); a page the core rejects, or one over 16 MiB (PDFGEN_ERR_CORE,
 * with the line and the feature in pdfgen_last_error()). On every error the document is unchanged. */
int32_t pdfgen_doc_add_html(PdfgenDoc *doc, const uint8_t *html, size_t len, int32_t flags);

/* Creates a table with ncols columns of the given widths in points, and the given font size.
 * Returns NULL on error (message in pdfgen_last_error()): widths NULL, ncols 0, or any width or the font
 * size not finite and > 0 (a font size below 1 fails later, in pdfgen_doc_render()). widths is copied. Release with pdfgen_table_free(). */
PdfgenTable *pdfgen_table_new(const float *widths, size_t ncols, float font_size);

/* Frees a table. t may be NULL. */
void pdfgen_table_free(PdfgenTable *t);

/* Sets the header row from n NUL-terminated UTF-8 strings (copied). */
int32_t pdfgen_table_set_header(PdfgenTable *t, const char *const *cells, size_t n);

/* Appends a row of n NUL-terminated UTF-8 strings (copied). A row with more cells than the table has
 * columns is not rejected here: pdfgen_doc_render() fails with PDFGEN_ERR_CORE. */
int32_t pdfgen_table_add_row(PdfgenTable *t, const char *const *cells, size_t n);

/* Copies the table's current state into the document. The caller still owns t and must free it; later
 * changes to t do not affect the document. */
int32_t pdfgen_doc_add_table(PdfgenDoc *doc, const PdfgenTable *t);

/* Like pdfgen_doc_add_table(), but the header and the body are set in an added font: font is a code from
 * pdfgen_doc_add_font() for this document. Widths come from the font's advances and cells wrap as text does;
 * an added font is one face, so the header is not bold (its grey shading marks it). A PDF/A document needs
 * this function for every table, since the built-in faces are not embedded.
 * Errors: NULL doc or t (PDFGEN_ERR_NULL); a built-in code (0 to 3) or a code that is not one of this
 * document's added fonts (PDFGEN_ERR_ARG; use pdfgen_doc_add_table() for the built-in faces). */
int32_t pdfgen_doc_add_table_with_font(PdfgenDoc *doc, const PdfgenTable *t, int32_t font);

/* Renders the document to PDF bytes. On success *out_data points to *out_len bytes, to be released with
 * pdfgen_buffer_free(*out_data, *out_len). On failure *out_data is NULL and *out_len is 0. Besides the
 * row-width case above, it fails with PDFGEN_ERR_CORE when a text size is below 1 or above the text height / 1.2
 * (618.33 on the default page, at most 1000), a
 * table font size is below 1 or above 1000, a column width is at most 8 or above 32767, the column
 * widths add up to more than 32767 less the left margin (32717 by default), a table has more columns than PDFGEN_LIMIT_COLUMNS (256 unless
 * lowered), a table row (together with the header) is taller than a page, or the layout needs more
 * pages than PDFGEN_LIMIT_PAGES (10000 unless lowered) or more bytes of uncompressed page content, image
 * data and font data than PDFGEN_LIMIT_CONTENT_BYTES (256 MiB unless lowered), or an image would render
 * with a zero-sized side, or a used font's glyph data is malformed in a way only subsetting can see. The
 * document is not consumed: it can be changed and rendered again. */
int32_t pdfgen_doc_render(const PdfgenDoc *doc, uint8_t **out_data, size_t *out_len);

/* Frees a buffer from pdfgen_doc_render(). data and len must be exactly what that call returned; free
 * each buffer once. data may be NULL. */
void pdfgen_buffer_free(uint8_t *data, size_t len);

/* Reading back. The functions below read what a document holds (what the pdfgen_doc_set_* functions set) and
 * measure text. They change nothing.
 *
 * What each one does with its pointers:
 *  - A NULL doc or out pointer is PDFGEN_ERR_NULL; no out pointer is touched.
 *  - An out pointer is written only on success. After an error it holds what the caller put there, so do not read
 *    it. (pdfgen_doc_render() and pdfgen_doc_get_limit() clear theirs; these do not.)
 *
 * Text values (a metadata field, a header or footer slot, a font name) come back as a buffer, the way
 * pdfgen_doc_render() returns the file: on success *out_data points to *out_len bytes to be released with
 * pdfgen_buffer_free(*out_data, *out_len). The bytes are the UTF-8 text followed by one NUL, so *out_len counts the
 * NUL (the text is *out_len - 1 bytes) and *out_data can be used as a NUL-terminated string. A text that is not
 * set is *out_data == NULL and *out_len == 0 (and pdfgen_buffer_free(NULL, 0) is allowed); a text that is set is
 * never empty (setting "" clears it), so the two cannot be confused. */

/* Reads the page size and the margins in points, as set by pdfgen_doc_set_page(): 595 x 842 with 50 on every
 * side until changed. All six out values are written.
 * Errors: NULL doc or any out pointer (PDFGEN_ERR_NULL). */
int32_t pdfgen_doc_get_page(const PdfgenDoc *doc, float *out_width, float *out_height, float *out_margin_top,
                            float *out_margin_right, float *out_margin_bottom, float *out_margin_left);

/* Reads one metadata field. field is a PDFGEN_META_* id. A field never set (or cleared) is not set: *out_data is
 * NULL. A text field comes back exactly as stored (UTF-8). A date comes back as "YYYY-MM-DDTHH:MM:SS" followed by
 * "Z" for a zero offset or "+HH:MM" / "-HH:MM", for example "2026-11-29T14:45:26+08:00"; a date set with
 * "+00:00" comes back with "Z". The result is accepted by pdfgen_doc_set_metadata().
 * Errors: NULL doc, out_data or out_len (PDFGEN_ERR_NULL); an unknown field id (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_get_metadata(const PdfgenDoc *doc, int32_t field, uint8_t **out_data, size_t *out_len);

/* Reads the text of one header or footer slot as set by pdfgen_doc_set_page_text(), with {page}, {pages}, {{ and
 * }} as written, not expanded. slot is a PDFGEN_SLOT_* id. A slot with no text is not set: *out_data is NULL.
 * Errors: NULL doc, out_data or out_len (PDFGEN_ERR_NULL); an unknown slot id (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_get_page_text(const PdfgenDoc *doc, int32_t slot, uint8_t **out_data, size_t *out_len);

/* Reads the font and the size in points of the header or the footer band (Helvetica, 9 until changed). band is
 * a PDFGEN_BAND_* id. *out_font is a PDFGEN_FONT_* code or a code of pdfgen_doc_add_font() for this document.
 * Errors: NULL doc, out_font or out_size (PDFGEN_ERR_NULL); an unknown band id (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_get_page_band_style(const PdfgenDoc *doc, int32_t band, int32_t *out_font, float *out_size);

/* Reads the numbering of pdfgen_doc_set_page_numbering(): *out_first_page_number is the number {page} shows on the
 * first page (1 until changed) and *out_skip_first_page is 1 if the first page has no header and footer, else 0.
 * Errors: NULL doc or any out pointer (PDFGEN_ERR_NULL). */
int32_t pdfgen_doc_get_page_numbering(const PdfgenDoc *doc, uint32_t *out_first_page_number,
                                      int32_t *out_skip_first_page);

/* Reads the PDF/A level: PDFGEN_PDFA_OFF or PDFGEN_PDFA_4.
 * Errors: NULL doc or out_level (PDFGEN_ERR_NULL). */
int32_t pdfgen_doc_get_pdfa(const PdfgenDoc *doc, int32_t *out_level);

/* Reads the PDF/UA level: PDFGEN_PDFUA_OFF or PDFGEN_PDFUA_2.
 * Errors: NULL doc or out_level (PDFGEN_ERR_NULL). */
int32_t pdfgen_doc_get_pdfua(const PdfgenDoc *doc, int32_t *out_level);

/* Reads the encryption of pdfgen_doc_set_encryption(): *out_level is PDFGEN_ENCRYPT_OFF or PDFGEN_ENCRYPT_AES256,
 * and *out_permissions the sum of PDFGEN_PERM_* flags as it was passed, PDFGEN_PERM_ACCESSIBILITY included only if
 * it was passed (it has no effect either way). With encryption off *out_permissions is 0. The passwords can not
 * be read back.
 * Errors: NULL doc, out_level or out_permissions (PDFGEN_ERR_NULL). */
int32_t pdfgen_doc_get_encryption(const PdfgenDoc *doc, int32_t *out_level, int32_t *out_permissions);

/* Reads the PostScript name of a font: font is a PDFGEN_FONT_* code or a code from pdfgen_doc_add_font() for this
 * document. A built-in face gives "Helvetica", "Helvetica-Bold", "Courier" or "Courier-Bold"; an added font gives
 * the name its file declares, cut to the characters A-Z a-z 0-9 _ - and 40 of them, or "Embedded" if there is none.
 * The text is returned as described above and is never NULL on success.
 * Errors: NULL doc, out_data or out_len (PDFGEN_ERR_NULL); a font code that is not a built-in code or one of this
 * document's added fonts (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_font_name(const PdfgenDoc *doc, int32_t font, uint8_t **out_data, size_t *out_len);

/* Measures text: *out_width is the width in points of text on one line in font at size, so a caller can lay out
 * its own content (right-align a number, fit a label). font, text and size are the arguments of
 * pdfgen_doc_add_text(), with the same codes (an added font's code works on the document that added it) and the
 * same UTF-8 text; size must be finite and > 0.
 *  - The width is the sum of the advance widths of the characters, times size / 1000. There is no kerning (the
 *    library does none) and no wrapping: the text is one line, and a newline is just one more character.
 *  - Built-in faces are measured as they are written, in WinAnsi: printable ASCII (U+0020 to U+007E) and U+00A0
 *    to U+00FF are themselves, with the advance width of the face's Adobe AFM glyph for that WinAnsi code. Every other character
 *    is written as "?" and measured as "?" (Helvetica and Helvetica-Bold: 556 and 611; Courier faces: 600 like any
 *    character). That includes control characters (TAB and newline too), U+0080 to U+009F, the euro sign, curly
 *    quotes, dashes beyond ASCII, every character outside Latin-1 (Cyrillic, CJK, emoji), and each of them
 *    counts once.
 *  - An added font is measured by its glyph advances: a character the font has no glyph for counts as the
 *    advance of glyph 0, which is also what is drawn, and no character counts for less than 1/1000 em.
 *  - The empty string is 0.
 * Errors: NULL doc, text or out_width (PDFGEN_ERR_NULL); invalid UTF-8 (PDFGEN_ERR_UTF8); a bad font code or a
 * size that is not finite and > 0, or one so large that the width is not finite (PDFGEN_ERR_ARG). */
int32_t pdfgen_doc_text_width(const PdfgenDoc *doc, const char *text, int32_t font, float size, float *out_width);

#ifdef __cplusplus
}
#endif

#endif /* PDFGEN_H */
