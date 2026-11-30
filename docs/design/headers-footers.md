# Design note: headers, footers and page numbers

Status: implemented in the Rust core, the C ABI and all five wrappers, not yet released. The open questions are answered by the proposals in "Decisions", adopted under the owner's instruction "continue with all the roadmap items"; the owner can overrule any of them. Written against v0.5.0 (`core/src/lib.rs`, `ffi/src/lib.rs`).
Roadmap item: P1, "Headers, footers and page numbering" (see `ROADMAP.md`).

## Problem

A pdfgen page holds only what the blocks put there. There is no way to print a running title at the top, a page number at the bottom or "Page 3 of 12". The second form needs the total page count, which exists only after the whole layout is done.

Facts about the current layout that shape the design (`core/src/lib.rs`):

- Pages are A4 (595 x 842 pt) with a fixed 50 pt margin. Body text, tables and images never enter the margin (`Layout::text` breaks the page when `y - lh < MARGIN`).
- Each page is a `PageBuf` with a content buffer and the images it uses. `Layout::finish` deflates each buffer and writes the page object, whose `/Resources` list every built-in face and every added font a used document text touches.
- Every append goes through `Layout::room`, so the content cap (`Limits::max_content_bytes`) covers anything written to a page.
- `/Contents` is one stream per page, so drawing after layout is just appending to a page's buffer.

## Goals

1. A caller can set up to three texts (left, centre, right) in a header band and three in a footer band, with a font and a size per band.
2. A text can contain the current page number and the total page count.
3. Page numbers can start at a number other than 1, and the first page can be left without a header and footer (a title page).
4. A document that sets nothing produces byte-identical output to v0.5.0 (`builtin_golden.rs` holds).
5. Nothing moves: the body text area is unchanged, so adding a header or footer never changes where the body breaks.
6. The same control exists in the Rust core, the C ABI and all five wrappers.

## Non-goals

- Different content on odd and even pages, per-section headers, headers that depend on the content of the page.
- Images, lines, colours or tables in a header or footer. Text only.
- Wrapping: a slot is one line.
- Roman or lettered page numbers, locale digits.
- Changing the page size or the margin (still fixed).
- Marking headers and footers as artifacts for accessibility. That belongs to tagged PDF (PDF/UA, `ROADMAP.md`); the drawing code is kept in one function so the marking can be added there.

## Design

### 1. Where the bands go

Inside the margin, so the body is not affected:

- header baseline at `PAGE_H - 30` (30 pt from the top edge), footer baseline at 30 pt from the bottom edge;
- left text starts at x = 50, right text ends at x = 545, centre text is centred on x = 297.5.

The margin is 50 pt, so the size of a band's font is limited to 1 to 20 pt (the cap height of 20 pt text is under 15 pt, which keeps the text inside the margin above 30 pt from the edge). A size outside that range is `Error::BadHeaderFooter`.

### 2. Text and placeholders

A slot is a string of at most 1024 bytes of UTF-8 with the control-character rules of the metadata text fields (none except TAB, LF and CR; LF and CR are rejected here because a slot is one line, so TAB is the only control character left, and it is drawn as a space). Placeholders:

| Text | Becomes |
|---|---|
| `{page}` | the page number: `first_page_number` plus the zero-based page index |
| `{pages}` | the number of the last page: `first_page_number` plus the page count minus 1 |
| `{{` and `}}` | `{` and `}` |

Any other use of `{` or `}` is `Error::BadHeaderFooter` when the text is set, so a typo such as `{pag}` fails early instead of printing literally.

`{pages}` is the number of the last page, not the page count, so with `first_page_number = 5` and 3 pages the footers read "5 of 7", "6 of 7", "7 of 7". With the default start of 1 the two are the same.

Characters are encoded as the rest of the document encodes text: WinAnsi for a built-in face (other characters become `?`), glyph ids for an added font.

### 3. Rust API

```rust
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Band {
    pub left: Option<String>,
    pub center: Option<String>,
    pub right: Option<String>,
    pub font: FontRef,   // default Helvetica
    pub size: f32,       // default 9.0, 1 to 20
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HeaderFooter {
    pub header: Band,
    pub footer: Band,
    pub first_page_number: u32,   // default 1, at most 1_000_000
    pub skip_first_page: bool,    // default false
}

impl Document {
    pub fn set_header_footer(&mut self, hf: HeaderFooter) -> Result<(), Error>;
    pub fn header_footer(&self) -> &HeaderFooter;
}
```

Both structs implement `Default` (every slot `None`, Helvetica 9 pt). A band with all three slots `None` draws nothing. `set_header_footer` validates everything and replaces the whole value, or fails with the new `Error::BadHeaderFooter(String)` and keeps the old one (the shape of `set_limits` and `set_metadata`). An added font must belong to the document (checked as `add_text` does at render; here as well, so the failure is early). `Document` is `Clone`, and a clone keeps its header and footer.

### 4. What `render` does

Nothing, when both bands have no text. Otherwise, after the last block is laid out and before `finish`, a new `Layout::decorate` visits every page once (skipping page 0 when `skip_first_page`), builds each slot's text for that page, measures it and appends the text to that page's content. The page count is known at that point, so `{pages}` needs no second layout.

- Measuring uses the same widths as layout (`Font::char_width`, `Glyphs::glyph`). The right slot's x is `545 - width`, the centre slot's `297.5 - width / 2`.
- Slots in one band must not overlap: if the left slot's right edge, the centre slot's left edge or the right slot's left edge cross on any page, `render` fails with `Error::BadDimension` naming the band and the page. A 3-digit page number in a tight band is the case to catch, which is why the check runs per page.
- Every append goes through `Layout::room`, so the content cap holds and `TooLarge` is the failure. `put_text` and `put_custom` take the page to write to instead of always using the last page.
- Added fonts used only in a header or footer are marked used (`use_font`) and so are embedded, and their glyphs enter the `ToUnicode` map. The `/Resources` of a page already lists every used font, so no page-object change is needed.
- Header and footer text is appended after the body, so it is drawn on top and the content stream's order stays "body first".

### 5. C ABI

Three functions and constants, so a later slot or option is a new constant and no new function:

```c
#define PDFGEN_SLOT_HEADER_LEFT   0
#define PDFGEN_SLOT_HEADER_CENTER 1
#define PDFGEN_SLOT_HEADER_RIGHT  2
#define PDFGEN_SLOT_FOOTER_LEFT   3
#define PDFGEN_SLOT_FOOTER_CENTER 4
#define PDFGEN_SLOT_FOOTER_RIGHT  5
#define PDFGEN_BAND_HEADER 0
#define PDFGEN_BAND_FOOTER 1

int32_t pdfgen_doc_set_page_text(PdfgenDoc *doc, int32_t slot, const char *text);
int32_t pdfgen_doc_set_page_band_style(PdfgenDoc *doc, int32_t band, int32_t font, float size);
int32_t pdfgen_doc_set_page_numbering(PdfgenDoc *doc, uint32_t first_page_number, int32_t skip_first_page);
```

`text` is NUL-terminated UTF-8; NULL or `""` clears the slot. `font` is a built-in code or the code `pdfgen_doc_add_font` returned, as in `pdfgen_doc_add_text`. Errors follow the metadata function: NULL doc `PDFGEN_ERR_NULL`; invalid UTF-8 `PDFGEN_ERR_UTF8`; an unknown slot or band, an unknown font code, a rejected text or size, or a number above the cap `PDFGEN_ERR_ARG`, with the old value kept. `render` failures stay `PDFGEN_ERR_CORE`. No getter (as for metadata).

### 6. Wrappers

| Wrapper | Shape (names follow each wrapper's conventions) |
|---|---|
| .NET | `enum PdfPageSlot`, `enum PdfBand`; `SetPageText(PdfPageSlot, string?)`, `SetPageBandStyle(PdfBand, PdfFont, float)` and an overload taking a `CustomFont`, `SetPageNumbering(uint firstPageNumber, bool skipFirstPage)` |
| Node.js | `PageSlot`, `Band` objects; `setPageText(PageSlot.FooterCenter, 'Page {page} of {pages}')`, `setPageBandStyle(Band.Footer, font, size)`, `setPageNumbering(first, skipFirst)` |
| Python | `PageSlot`, `Band` `IntEnum`; `set_page_text`, `set_page_band_style`, `set_page_numbering` |
| Java | `enum PageSlot`, `enum Band`; `setPageText`, `setPageBandStyle` (overloads for `Font` and `CustomFont`), `setPageNumbering` |
| Go | `type PageSlot int`, `type Band int`; `SetPageText`, `SetPageBandStyle`, `SetPageNumbering` |

Each setter returns the document where the wrapper's other setters do. A font handle from another document is rejected before any native call, as `addText` does.

## Testing

- **Unchanged defaults:** `builtin_golden.rs` and the whole suite pass untouched; a default `HeaderFooter` set explicitly renders byte-identical to never setting it.
- **Placeholders:** `{page}`, `{pages}`, `{{`, `}}`, a start other than 1, `{pages}` with a start other than 1, and a stray `{`, `}` or `{pag}` rejected when set.
- **Content:** read each page's content stream back with `lopdf` and check the text, its baseline y, and its x for left, centre and right.
- **Skip first page:** page 0 has no header or footer and page 1 does, with the number still counting page 0.
- **Overlap:** a long left slot and a centre slot that collide fail `render` with `BadDimension` and name the page; the same slots on a document where only the page number's digit count changes fail on exactly the page where the number gets wider.
- **Added fonts:** a header in an added font embeds the font, its subset has the glyphs of the page numbers, and a font from another document is rejected.
- **Validation:** size 0.9, 1, 20 and 20.1, NaN; 1024 and 1025 bytes; control characters; `first_page_number` 0, 1 and one above the cap; failed set keeps the old value; clone keeps it.
- **Limits:** a small `max_content_bytes` fails with `TooLarge` while decorating and never lets the buffer pass the cap.
- **Determinism:** two renders equal.
- **External checkers:** every test PDF goes through `qpdf --check` and the Arlington model (`external_pdfs`).
- **C ABI and wrappers:** set, clear, bad slot, bad font, bad text, NULL doc; set a footer in each wrapper, render and check the bytes for the text of page 1.
- **Docs:** README section, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S1 | Core: `Band`, `HeaderFooter`, `set_header_footer`, `Error::BadHeaderFooter`, `Layout::decorate`, tests | Core tests pass, defaults byte-identical |
| S2 | C ABI, header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README, roadmap, decision log | Docs match behaviour |

It adds a public `Error` variant and public types, so it is a minor release: 0.6.0.

## Risks

- **Text that does not fit.** A slot wider than the page is an overlap or an off-page draw. The per-page overlap check fails it, and a single slot wider than the text width (495 pt) is rejected as `BadDimension` at render.
- **Margins are fixed.** A header at 30 pt from the edge suits the 50 pt margin; if margins ever become configurable, the band positions have to follow.
- **Cost.** One short line per slot per page, counted against the content cap, so a 10 000-page document with six 1 KiB slots is still bounded by `max_content_bytes`.
- **A new `Error` variant** breaks exhaustive `match` on `Error`, as `BadMetadata` did.
- **Accessibility.** Untagged header and footer text is read by assistive technology as body text. It becomes an artifact when tagged PDF arrives (PDF/UA).

## Decisions

Each was an open question with a proposal; all proposals were adopted.

1. **Margin placement, not a reserved area.** The body text area stays as it is, so the output of existing documents never changes when a header is added. Rejected: reserving space inside the text area, which would move page breaks.
2. **Three slots per band, one line each.** Covers the usual layouts (title left, date right, page number centre). Rejected: a free-form block with wrapping, which needs its own layout rules.
3. **Placeholders `{page}` and `{pages}` with `{{ }}` escapes, validated when set.** Rejected: callbacks (do not cross the C ABI), a fixed "Page N of M" format (too rigid).
4. **`{pages}` is the number of the last page.** It agrees with the page numbers printed on the pages when the numbering does not start at 1.
5. **A start number and `skip_first_page`.** The two common needs (a title page, continuing numbering); both are two scalar options.
6. **Overlapping slots fail `render`.** Silent overlap prints unreadable text; clipping or shrinking would hide a bug. `BadDimension` is the existing error for geometry that cannot be laid out.
7. **Size 1 to 20 pt.** Keeps the band inside the margin.
8. **Three ABI functions** (text per slot, style per band, numbering) rather than one wide function, so each call has a short argument list in every wrapper.
9. **0.6.0, alone.**
