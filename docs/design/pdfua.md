# Design note: PDF/UA (tagged PDF)

Status: implemented, unreleased (after v0.7.0) (written against v0.7.0; it assumes the PDF/A work of `docs/design/pdfa.md` has landed, in particular `Block::FontTable`). The owner approved the proposals in "Decisions" in advance ("I accept your recommendations along the way").
Roadmap item: P2, "PDF/UA accessibility" (see `ROADMAP.md`).

## Problem

A pdfgen file is a stream of drawing operators. A screen reader gets no structure from it: no headings, no paragraphs, no table cells, no alternative text for an image, no reading order, and headers and footers are read as body text. The roadmap's stated gap is a tagged structure tree. Facts about the code:

- `Layout` appends text with `put_text`/`put_custom`, tables with `draw_row`, images with `Do`, and header and footer text in `decorate`. None of it is wrapped in marked content, so nothing can be tagged.
- The catalog has `/Lang` when `Metadata::language` is set (v0.5.0) and an XMP stream with `dc:title` when a title is set. There is no `/MarkInfo`, `/StructTreeRoot`, `/ViewerPreferences`, `pdfuaid` identification, `/StructParents` on pages or `/Tabs`.
- Links (v0.7.0) are annotations with no `/Contents`, no `/StructParent`, and no structure element, which PDF/UA forbids.
- The built-in faces are not embedded; PDF/UA requires embedded fonts, so, as for PDF/A, text must use an added font.
- `Block::Text` has no notion of a heading, and an `Image` has nowhere to put alternative text.

## Goals

1. `Document::set_pdfua(Some(PdfuaLevel::Ua2))` makes `render` produce a tagged PDF 2.0 file that conforms to PDF/UA-2 (ISO 14289-2:2024), or fail with `Error::BadPdfUa` naming the block that cannot conform.
2. Every piece of page content is either tagged, as part of a structure element in reading order, or marked as an artifact. Reading order is block order.
3. A caller can mark a text block as a heading (levels 1 to 6), give an image or SVG alternative text, or mark it decorative (an artifact).
4. A document that does not call `set_pdfua` renders byte-identical to the previous release.
5. It combines with PDF/A: both identifications go in the one XMP packet.
6. The same control exists in the Rust core, the C ABI and all five wrappers.
7. The files validate with veraPDF's PDF/UA profile in CI where veraPDF supports the profile (risk 1).

## Non-goals

- PDF/UA-1 (PDF 1.7 based). Only part 2.
- Lists, figures with captions, footnotes, notes, formulas, `Div`/`Sect`/`Art` grouping, and `Span` language changes: pdfgen has no such blocks. The structure is `Document`, `H1` to `H6`, `P`, `Table` with `TR`/`TH`/`TD`, `Figure`, `Link`.
- A language per block. The document language (`Metadata::language`) applies to everything.
- Reading order different from block order, role maps and custom structure types, tagging an existing untagged PDF.
- PDF/UA conformance checking beyond what `render` can know (the caller writing a meaningful heading, or good alternative text). The library checks presence, not quality.
- Colour contrast and font size rules (content design, not file structure).

## Design

### 1. Role API

Roles attach to the most recently added block, as `link_last` does (the C ABI cannot nest blocks):

```rust
impl Document {
    /// Makes the last text block a heading of `level` 1 to 6 (default: a paragraph).
    pub fn heading_last(&mut self, level: u8) -> Result<(), Error>;
    /// Alternative text for the last image or SVG block (1 to 1024 bytes, no control character but TAB, LF, CR).
    pub fn alt_last(&mut self, text: &str) -> Result<(), Error>;
    /// Marks the last image, SVG or text block as decorative: an artifact, skipped by assistive technology.
    pub fn artifact_last(&mut self) -> Result<(), Error>;
    pub fn set_pdfua(&mut self, level: Option<PdfuaLevel>);
    pub fn pdfua(&self) -> Option<PdfuaLevel>;
}
#[non_exhaustive] pub enum PdfuaLevel { Ua2 }
```

They fail with `Error::BadPdfUa` (and leave the document unchanged) when there is no block, the block is the wrong kind (a heading on an image, alt text on text, any role on a table, page break, anchor or bookmark), the block already has that role or a different one, or the value is invalid. The roles are stored in a side list `(block index, Role)` as links are, so no `Block` variant changes. They are accepted whether or not PDF/UA is on (they are ignored when it is off), so a caller can build the document once and switch the mode.

### 2. What `render` checks (before layout)

PDF/UA mode fails with `BadPdfUa`, naming the block, if:

| Input | Why |
|---|---|
| a built-in face: any `Block::Text`, `Block::Table` or a header or footer band with text | fonts must be embedded (as PDF/A, decision 2) |
| `Metadata::title` is missing | PDF/UA requires a title in the XMP and `DisplayDocTitle` |
| `Metadata::language` is missing | the document language is required |
| an image or SVG with neither alt text nor `artifact_last` | every figure needs alternative text or to be decorative |
| a heading level that skips (H1 then H3) | PDF/UA-2 forbids skipped heading levels; the first heading is H1 |
| a link whose block has no text and no alt text (an unnamed image link) | the link annotation needs `/Contents` |

### 3. What `render` writes

The structure follows ISO 32000-2 14.7 and ISO 14289-2.

- **Catalog:** `/MarkInfo << /Marked true >>`, `/StructTreeRoot`, `/ViewerPreferences << /DisplayDocTitle true >>`, `/Lang` from the metadata. XMP gains `pdfuaid:part` 2 and `pdfuaid:rev` 2024, and the XMP is written even when the document has no other metadata (it always has a title here).
- **Pages:** `/StructParents n` and `/Tabs /S` on every page.
- **Marked content:** text is written as `/P << /MCID n >> BDC BT ... ET EMC` (the tag is `P`, `H1` to `H6`, `TH`/`TD` or `Figure`), one marked-content sequence per line or cell, MCIDs counted per page from 0. Anything drawn that is not content (the table's shading and cell borders, the header and footer bands, repeated table header rows on pages after the first, the SVG viewport clip) is wrapped in `/Artifact BMC ... EMC`; header and footer text uses `/Artifact << /Type /Pagination /Subtype /Header >> BDC` and `/Footer`.
- **Structure tree:** one root `Document` element in `/StructTreeRoot /K`, children in block order:
  - a text block is `P` or `H1`..`H6` with one marked-content reference (`<< /Type /MCR /Pg page /MCID n >>`) per line; a block that crosses a page has references on both pages;
  - a table is `Table > TR > TH | TD`, one cell per cell, each cell's lines as marked content references, header cells with `/A << /O /Table /Scope /Column >>`; the header row repeated on later pages is an artifact and is not in the tree;
  - an image or SVG is `Figure` with `/Alt` and one reference;
  - a linked text block is `P > Link`, a linked image `Figure > Link`... PDF/UA wants the `Link` element to contain both the content reference and an object reference to the annotation: `Link` holds the block's marked content and `<< /Type /OBJR /Pg page /Obj annot >>`, and sits inside the `P` or `Figure`.
- **Parent tree:** `/ParentTree` is a number tree (`/Nums`) mapping each page's `/StructParents` key to the array of its structure elements by MCID, and each annotation's `/StructParent` key to its `Link` element. `/ParentTreeNextKey` is set.
- **Link annotations:** `/Contents` (the first 256 bytes of the block's text, cut on a character boundary, or its alt text) and `/StructParent`, and `/F 4` (the Arlington `/F` checker fix of the PDF/A work).
- **Bookmarks and anchors:** unchanged (they are not content).
- **Object numbering:** new objects (the tree root, each element, the parent tree) take ids after everything v0.7.0 writes, so a non-PDF/UA file is byte-identical.
- **Size:** each tag costs bytes, so `Layout` counts them in `nav_bytes` (as links do) and `max_content_bytes` bounds a tagged document. The tree is built once from a flat list of `(kind, page, mcid, parent)` records, so building is linear.

### 4. Tables

`Layout::draw_row` currently interleaves shading, border and text operators per cell. In tagged mode each cell's shading and border go in an artifact sequence and its text in the cell's tagged sequences; the operator order inside a page is unchanged apart from the wrappers, so the picture is identical. Header cells are `TH` with a column scope; body cells are `TD`.

### 5. C ABI

```c
#define PDFGEN_PDFUA_OFF 0
#define PDFGEN_PDFUA_2   2
int32_t pdfgen_doc_set_pdfua(PdfgenDoc *doc, int32_t level);
int32_t pdfgen_doc_heading_last(PdfgenDoc *doc, int32_t level);
int32_t pdfgen_doc_alt_last(PdfgenDoc *doc, const char *text);
int32_t pdfgen_doc_artifact_last(PdfgenDoc *doc);
```

Errors as for `link_last`: NULL `PDFGEN_ERR_NULL`; invalid UTF-8 `PDFGEN_ERR_UTF8`; a rejected role or level `PDFGEN_ERR_ARG` (document unchanged, message in `pdfgen_last_error()`); a document that cannot conform fails `pdfgen_doc_render` with `PDFGEN_ERR_CORE`.

### 6. Wrappers

`SetPdfUa(PdfUaLevel)`, `HeadingLast(int)`, `AltLast(string)`, `ArtifactLast()` in .NET; `setPdfUa`, `headingLast`, `altLast`, `artifactLast` in Node.js and Java; `set_pdfua`, `heading_last`, `alt_last`, `artifact_last` in Python; `SetPdfUa`, `HeadingLast`, `AltLast`, `ArtifactLast` in Go. Return and error conventions as for the link methods.

## Testing

- **Unchanged defaults:** `builtin_golden.rs` and the suite pass untouched; a document without `set_pdfua` has no `/StructTreeRoot`, `/MarkInfo`, `BDC` or `/StructParents`.
- **Structure from the file:** read the PDF with `lopdf` and walk the tree: element types and nesting for text, headings, a table with a header row crossing a page, an image with alt text, a decorative image, a linked paragraph and a linked image; every MCR names a page and an MCID that exists in that page's content stream; every `BDC` MCID has exactly one reference; the parent tree maps every MCID back to its element and every annotation to its `Link`; the tree is acyclic and every element is reachable once.
- **Content coverage:** a content-stream walk proves that every drawing or text operator is inside a `BDC`/`BMC` sequence (tagged or artifact); a test document exercising every block type has no bare operator.
- **Refusals:** one test per row of the section 2 table, the role setters' error paths, and "roles are ignored when PDF/UA is off".
- **Heading levels:** H1 H2 H2 H3 H1 accepted; H1 H3, a first H2 and level 0 and 7 rejected.
- **veraPDF:** the corpus validates against the PDF/UA profile veraPDF supports for part 2, with zero failures (risk 1); and, combined with PDF/A, against PDF/A-4.
- **Arlington and qpdf:** every test PDF passes the Arlington check (which needs the models in decision 3) and `qpdf --check`.
- **Limits:** a small `max_content_bytes` fails a tagged document with `TooLarge`; a 10 000-page tagged document stays bounded and finishes in a time budget.
- **ABI and wrappers:** each function's errors; each wrapper renders a tagged file and a refusal raises with the block message.
- **Determinism and clone.** **Docs:** README section, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S0 | Vendor the Arlington models the tree needs (decision 3); extend the content checker for property-list `BDC`, `/Artifact` and MCID rules | `external_pdfs` accepts a tagged file |
| S1a | Role side list, `heading_last`, `alt_last`, `artifact_last`, `Error::BadPdfUa`, section 2 checks | unit tests |
| S1b | Marked content in `Layout` (text, tables, images, bands) behind a flag, the record list, the structure tree and parent tree in `finish`, link annotation changes | structure tests pass, defaults byte-identical |
| S1c | veraPDF corpus, combined PDF/A + PDF/UA | validator clean |
| S2 | C ABI (four functions), header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README, roadmap, decision log | Docs match behaviour |

Minor release: 0.10.0.

## Risks

1. **The validator.** veraPDF's PDF/UA-2 support may lag the standard. If the installed version has no part 2 profile, the corpus is checked with the PDF/UA-1 profile where its rules apply to a PDF 2.0 file, the gap is recorded in the decision log, and the structural tests above carry the weight. The README states which profile was run.
2. **Marked content in `Layout`** touches every drawing path; a missed operator breaks coverage. The content-coverage test is the guard.
3. **Size.** A tag per line and a structure element per block multiply object count; the content cap and the linear build bound it.
4. **Tables in tagged mode** move shading and border operators into artifact wrappers: the content stream changes only for PDF/UA documents.
5. **Presence, not quality.** A heading that is not a heading, or alt text of "image", passes. The README says so.
6. **A new `Error` variant** breaks exhaustive `match`, as before.

## Decisions

1. **PDF/UA-2 only** (it is the part for PDF 2.0).
2. **Roles attach to the last block (`heading_last`, `alt_last`, `artifact_last`)** rather than new block variants or fields, for the reasons of `link_last` (no breaking change to `Block`, ABI cannot nest).
3. **Vendor the Arlington models for the structure tree, unmodified, with approval** (`StructTreeRoot`, `StructElem`, `MarkInfo`, `ViewerPreferences`, `MCR`/`OBJR`, number tree and attribute models, as the checker demands). `AGENTS.md` requires the owner's approval, given in advance.
4. **Presence checks only; the first heading is H1 and levels cannot skip.**
5. **Header and footer text and the repeated table header row are artifacts.**
6. **Links: `Link` holds the content and the object reference; `/Contents` is the block's text or alt text.**
7. **Title and language are required in PDF/UA mode** (error, not a default).
8. **0.10.0, alone.**
