# Design note: hyperlinks and bookmarks

Status: implemented in v0.7.0 (written against v0.6.0: `core/src/lib.rs`, `ffi/src/lib.rs`). The open questions are answered by the proposals in "Decisions", adopted on the owner's instruction "go with the proposals". One deviation: link annotations carry no `/F` flag, because the Arlington `F` rule does not evaluate under PDF 2.0 in the test checker and the flag adds nothing to a link with no appearance.
Roadmap item: P1, "Hyperlinks and PDF bookmarks" (see `ROADMAP.md`). Annotations and forms (P2) reuse the link annotation written here.

## Problem

A pdfgen document has no navigation. A reader cannot click a web address, jump from a table of contents to a chapter, or open the bookmark panel of a viewer.

Facts about the current code that shape the design (`core/src/lib.rs`):

- A document is a list of `Block`s. `Layout` places them one at a time and tracks only the current page and `y`. Nothing records where a block ended up, which is what an internal link or a bookmark needs.
- A text block is wrapped into lines by `wrap`; each line is written at x = `MARGIN` with a pitch of `size * LEADING`. A table is drawn row by row (`draw_row`), an image by `Layout::image`.
- `Layout::finish` writes the objects with fixed ids: 1 catalog, 2 pages, 3 to 10 fonts, images, added fonts, then a (content, page) pair per page, then the Info dictionary and the XMP stream. A page object has no `/Annots`, and the catalog has no `/Outlines`.
- Every byte of page content, image data and font data is counted against `Limits::max_content_bytes` (`Layout::room`, `content_total`). Annotation and outline objects are new output that no limit covers yet.
- `Block` is a public enum, and `Block::Text` is built by callers directly, so a new field on an existing variant breaks them (decision 9 of `docs/design/decisions.md`). A new variant breaks only exhaustive matches.
- The `core/tests/arlington/` models, which `external_pdfs` checks every test PDF against, have no model for annotations, actions, outlines or destinations.

## Goals

1. A text block or an image can be a link to an external address or to a place in the same document.
2. A place in the document can be named (an anchor) so a link can point at it, including forward.
3. A document can carry bookmarks, a nested outline of titles that each jump to a place.
4. A document that uses none of this renders byte-identical to v0.6.0 (`core/tests/builtin_golden.rs` holds).
5. Nothing moves: links and bookmarks never change layout.
6. A hostile URI or title cannot make the output unsafe or unbounded.
7. The same control exists in the Rust core, the C ABI and all five wrappers.

## Non-goals

- A link on part of a text block. Wrapping is done by `wrap`, which keeps no offsets; a link covers the whole block. A caller who wants a clickable word makes it its own short block.
- Links in table cells, headers or footers.
- Any visible change to linked text (colour, underline). The library has no colour model yet; a link is invisible until it has one.
- Links to a page number, to a rectangle, or to another PDF (`/GoTo` with named destinations, `/GoToR`, `/Launch`, JavaScript, `file:` targets).
- Named-destination and page-label trees in the catalog. Destinations are written as explicit arrays.
- Alternative text (`/Contents`) and tagging of links. That belongs to tagged PDF (PDF/UA, `ROADMAP.md`).
- Bookmark colour, style, collapsed state or actions other than "go to".
- Page size or margin changes (still fixed).

## Design

### 1. Model

Three new things, none of which changes how existing blocks are laid out:

| Thing | What it is | Where it goes |
|---|---|---|
| **Anchor** | A name for a place in the flow. | `Block::Anchor { name }`, zero height |
| **Bookmark** | A title and a nesting level for a place in the flow. | `Block::Bookmark { title, level }`, zero height |
| **Link** | A target attached to one earlier block. | `Document::link_last`, kept beside the blocks |

An anchor or a bookmark is a marker in the block list. Its place is the top of the next thing `Layout` puts on a page: the first line of the next text block, the header row (or first row) of the next table, or the top of the next image. If a page break or the end of the document comes first, the place is the current position (the top of the new page after a page break). So a marker placed just before a heading that falls on a new page points at that page, never at the bottom of the previous one. A page break between a marker and its content does not move the marker (the next content is still found, on the new page).

A link is not a block, because the C ABI cannot nest blocks. It is stored as `(block index, Link)`, added by `link_last` for the most recently added block, so the indices ascend.

### 2. Targets and validation

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Link {
    /// An external address.
    Uri(String),
    /// An anchor of this document, by name.
    Anchor(String),
}
```

| Input | Rule | Failure |
|---|---|---|
| `Link::Uri` | 1 to 2048 bytes; every byte printable ASCII (0x21 to 0x7E; ISO 32000 makes a URI 7-bit ASCII, and a space or non-ASCII character must be percent-encoded by the caller, not silently rewritten); the scheme (text before the first `:`) is `http`, `https` or `mailto`, compared without case; something follows the `:` | `Error::BadLink`, from `link_last` |
| Anchor name (in `Block::Anchor` and `Link::Anchor`) | 1 to 64 bytes of `A-Z a-z 0-9 . _ -` | `Error::BadLink`; for the block, at `render` (as a bad text size is) |
| Duplicate anchor name | The second use is rejected, not silently the first or last | `Error::BadLink` at `render`, naming the name |
| `Link::Anchor` with no such anchor | Resolved after layout, so a forward link is fine; a name that never appears fails | `Error::BadLink` at `render` |
| `link_last` target block | The last block must be `Text`, `FontText` or `Image` and must not hold a link yet | `Error::BadLink` |
| Bookmark title | Not empty, at most 1024 bytes, the control-character rules of the metadata text fields (none except TAB, LF and CR) | `Error::BadBookmark` at `render` |
| Bookmark level | 1 to 8; the first bookmark is level 1; each next level is at most one more than the previous bookmark's. A jump (1 then 3) is an error, not clamped | `Error::BadBookmark` at `render`, naming the bookmark's position |

The scheme list is short on purpose: a viewer opens whatever the URI action names. `file:`, `javascript:`, `data:` and the rest stay out until someone needs them.

### 3. Rust API

```rust
pub enum Block {
    // existing variants unchanged
    /// Names the place of the next content. See [`Link::Anchor`].
    Anchor { name: String },
    /// A bookmark for the place of the next content.
    Bookmark { title: String, level: u8 },
}

impl Document {
    pub fn add_anchor(&mut self, name: &str) -> &mut Self;
    pub fn add_bookmark(&mut self, title: &str, level: u8) -> &mut Self;
    /// Makes the most recently added block a link. Fails with `Error::BadLink` and changes nothing
    /// if the target is not valid (see the table), there is no block, the last block is not a text
    /// or image block, or it is already a link.
    pub fn link_last(&mut self, link: Link) -> Result<(), Error>;
}
```

`add_anchor` and `add_bookmark` chain like `add_text` and defer validation to `render`, like every other block (sizes, table shape). `link_last` is fallible because it checks something the caller can fix at once. `Document` is `Clone`; a clone keeps its links.

Two new `Error` variants, `BadLink(String)` and `BadBookmark(String)`. They break exhaustive `match` on `Error` (as `BadMetadata` and `BadHeaderFooter` did), which makes this a minor release.

### 4. What `render` does

Nothing, when there is no anchor, bookmark or link. Otherwise:

1. **Validate** before layout: anchor names and uniqueness, bookmark titles and level sequence.
2. **Layout** with a `pending` list of unresolved markers in `Layout`. Each place where content is put on a page (`text` per line, `draw_row`, `image`) first calls `resolve_marks(page, top_y)` when the list is not empty (a single `is_empty` check otherwise). A marker resolves to `(page index, top_y)`, where `top_y` is the top of the line box (`self.y` before the line is subtracted), the top of the row, or the top of the image. At the end, markers still pending resolve to the current position.
3. **Record link rectangles** for a linked block as it is placed: for text, one quad per line, `[x0 y1 x1 y1 x0 y0 x1 y0]` with `x0 = MARGIN`, `x1 = MARGIN + width of the line` (measured with the same widths as layout: `Font::char_width`, `Glyphs::glyph`), `y0` the bottom and `y1` the top of the line box (pitch `size * LEADING`); for an image, the rectangle it is drawn in. Quads are grouped per page, because an annotation lives on one page.
4. **Resolve** `Link::Anchor` names against the anchors found, after layout.
5. **Write** in `finish`:
   - One link annotation per (linked block, page): `<< /Type /Annot /Subtype /Link /Rect [bounding box of the quads] /QuadPoints [...] /Border [0 0 0] /A << /S /URI /URI (...) >> >>`, or for an anchor `/Dest [page /XYZ 0 y null]` in place of `/A`. `/Border [0 0 0]` hides the viewer's default black box. The URI is written as a literal string with `\`, `(` and `)` escaped.
   - `/Annots [...]` in a page object, only on pages that have one.
   - If there are bookmarks: an outline root and one item per bookmark, with `/Title`, `/Parent`, `/Prev`, `/Next`, `/First`, `/Last`, `/Count` and `/Dest [page /XYZ 0 y null]`. Every item with children is open (a positive `/Count`); the root's `/Count` is the number of items. The title is written with the existing `pdf_text_string`.
   - Catalog: `/Outlines root 0 R /PageMode /UseOutlines`, so the bookmark panel opens. Nothing else in the catalog changes.

New objects are numbered after the XMP stream (annotations in page order, then the outline root, then the items in document order), so no existing object id moves and a document without them is byte-identical.

### 5. Size accounting

Annotation and outline objects are output the content cap must bound. `Layout` gets a `nav_bytes` counter, added to `content_total` beside `image_bytes` and `font_bytes`. It grows as each quad is recorded (a fixed 96 bytes) and as each annotation (192 bytes plus the URI length) and bookmark (192 bytes plus the title length) is created. Over `max_content_bytes`, `render` fails with `TooLarge`, as for any other content. No new `Limits` field and no new limit id in the C ABI. A 10 000-page document with a linked block of a million lines is bounded by the cap like any other large text.

### 6. C ABI

Three functions and two constants, so a later target kind is a new constant and no new function:

```c
#define PDFGEN_LINK_URI    0
#define PDFGEN_LINK_ANCHOR 1

int32_t pdfgen_doc_add_anchor(PdfgenDoc *doc, const char *name);
int32_t pdfgen_doc_add_bookmark(PdfgenDoc *doc, const char *title, int32_t level);
int32_t pdfgen_doc_link_last(PdfgenDoc *doc, int32_t kind, const char *target);
```

Strings are NUL-terminated UTF-8. Errors follow `pdfgen_doc_add_text` and the metadata functions: NULL doc or string `PDFGEN_ERR_NULL`; invalid UTF-8 `PDFGEN_ERR_UTF8`; an unknown `kind`, a `level` outside 1 to 8, or a `link_last` the core rejects (message in `pdfgen_last_error()`, the document unchanged) `PDFGEN_ERR_ARG`. Everything the core checks only at `render` (anchor names, duplicates, bookmark titles and level order, a missing anchor) fails `pdfgen_doc_render` with `PDFGEN_ERR_CORE`. All three exports stay inside `catch_unwind`, and all seven ABI sites change together (`tools/abi-check.py`).

### 7. Wrappers

| Wrapper | Shape (names follow each wrapper's conventions) |
|---|---|
| .NET | `AddAnchor(string)`, `AddBookmark(string, int level)`, `LinkLastToUri(string)`, `LinkLastToAnchor(string)` |
| Node.js | `addAnchor(name)`, `addBookmark(title, level)`, `linkLastToUri(uri)`, `linkLastToAnchor(name)` |
| Python | `add_anchor`, `add_bookmark`, `link_last_to_uri`, `link_last_to_anchor` |
| Java | `addAnchor`, `addBookmark`, `linkLastToUri`, `linkLastToAnchor` |
| Go | `AddAnchor`, `AddBookmark`, `LinkLastToURI`, `LinkLastToAnchor` |

Each returns the document where the wrapper's `addText` does, and raises the wrapper's error where `link_last` fails. The two `linkLast…` methods wrap one native call with the kind constant, so no wrapper exposes the constants.

## Testing

- **Unchanged defaults:** `builtin_golden.rs` and the whole suite pass untouched; a document with none of the new features renders byte-identical to v0.6.0.
- **Placement:** read each PDF back with `lopdf`. An anchor before a block that starts on a new page resolves to that page (not the previous one); an anchor before a page break resolves to the next content; an anchor at the end resolves to the current position; markers before a table and before an image resolve to their tops.
- **Link geometry:** a three-line text block gives three quads with the expected x and y; a block that spans a page break gives one annotation on each page; an image gives its rectangle; the text of a custom font and of a built-in face are measured with their own widths.
- **Internal links:** a forward link and a backward link resolve; a name that never appears fails with `BadLink`; a duplicate name fails.
- **URI rules:** accepted `http`, `https`, `HTTP`, `mailto`; rejected `javascript:`, `file:`, `data:`, no scheme, `http:` with nothing after it, a space, a non-ASCII byte, a control byte, 2048 and 2049 bytes; `(`, `)` and `\` in a URI are escaped and read back unchanged.
- **`link_last`:** with no block, after a table, after a page break, after an anchor, a second time on the same block; each fails and leaves the document unchanged.
- **Bookmarks:** a nested sequence (1, 2, 2, 3, 1) gives the right `/Parent`, `/Prev`, `/Next`, `/First`, `/Last` and `/Count`; a first level of 2, a jump from 1 to 3, level 0 and 9 fail; an empty title, 1024 and 1025 bytes and a control character; a non-ASCII title round-trips through `/Title`; the catalog gets `/Outlines` and `/PageMode /UseOutlines` only when there is a bookmark.
- **Limits:** a small `max_content_bytes` fails with `TooLarge` while recording quads, and the counter, not the page buffer, is what trips it.
- **Determinism:** two renders equal; a clone keeps its links.
- **External checkers:** every test PDF goes through `qpdf --check` and the Arlington model (`external_pdfs`), which needs the models in decision 2.
- **C ABI and wrappers:** set, bad kind, bad level, NULL doc and NULL string, invalid UTF-8, `link_last` with no block; in each wrapper, a linked paragraph and two bookmarks render, and the bytes hold `/Subtype /Link`, the URI and `/Outlines`.
- **Docs:** README section, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S0 | Vendor the Arlington models for the new objects (owner approval, decision 2) | `external_pdfs` accepts a link and a bookmark PDF |
| S1 | Core: `Link`, `Block::Anchor`, `Block::Bookmark`, `link_last`, `Error::BadLink`, `Error::BadBookmark`, marker resolution, annotations, outlines, size accounting, tests | Core tests pass, defaults byte-identical |
| S2 | C ABI, header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README, roadmap, decision log | Docs match behaviour |

It adds public types and two `Error` variants, so it is a minor release: 0.7.0.

## Risks

- **Invisible links.** Without colour or underline, a reader cannot see what is clickable. This ships anyway because the library has no colour model; a later styling feature must not change the link API.
- **A viewer opens the URI.** The scheme allowlist and the ASCII rule are the whole defence; the library never fetches or follows a link.
- **Marker semantics.** "The next thing placed" is easy to explain but surprising if a caller puts an anchor after a heading expecting the heading. The docs say: add the anchor or bookmark before the block it names.
- **Whole-block links.** A long paragraph that is one link is all clickable. The workaround is a short block of its own.
- **Table links are missing.** The usual "contents with page numbers" cannot be a table with a link per row; it has to be text blocks.
- **Accessibility.** Links carry no `/Contents` and are not tagged; PDF/UA will need both.
- **A new `Error` pair** breaks exhaustive `match` on `Error`, as before.
- **Validation split.** Names and bookmarks fail at `render`, `link_last` fails at the call. This matches how sizes and metadata are already treated, at the cost of two moments of failure.

## Decisions

Each is an open question with a proposal. None is adopted until the owner says so.

1. **Markers and a side list, not new fields.** Anchors and bookmarks are zero-height blocks and a link is attached to the last block. Rejected: a `link` field on `Block::Text` (breaks callers that build the variant, decision 9), a `Block::Link` wrapping another block (the C ABI cannot nest).
2. **Vendor Arlington models, with approval.** `core/tests/arlington/` has no model for `Annot`, `AnnotLink`, `ActionURI`, `Outlines`, `OutlineItem` or the destination array, so `external_pdfs` would reject every test PDF with a link or a bookmark. `AGENTS.md` forbids changing that directory without the owner's approval, the case decisions 26 and 40 settled. Proposal: approve vendoring the missing models unmodified, with `SOURCE.txt` updated, as slice S0. The alternative is to keep link PDFs out of `test-output/`, as custom-font PDFs were before decision 40, which leaves them unchecked.
3. **Schemes `http`, `https`, `mailto`.** Rejected: allow any scheme (`file:` and `javascript:` in a document built from untrusted input), no scheme check (the same).
4. **Reject non-ASCII and spaces in a URI.** Rejected: percent-encode for the caller, which hides which encoding was chosen.
5. **Duplicate anchor names and bookmark level jumps are errors.** Rejected: last name wins, clamp levels; both hide a bug in the caller's document.
6. **Whole-block links only.** Rejected: link a character range, which needs `wrap` to return offsets and the quad code to follow a wrapped line.
7. **Explicit destination arrays, no name tree.** Smaller and valid; a name tree only matters for links from other documents.
8. **`/PageMode /UseOutlines` with bookmarks.** Without it most viewers keep the panel closed and the bookmarks go unseen. Rejected: leave the viewer default.
9. **Size accounting through `max_content_bytes`, no new limit.** Rejected: a new `Limits` field, which adds a limit id to the C ABI and five wrappers for a bound the existing cap already gives.
10. **Three ABI functions** (anchor, bookmark, link with a kind) rather than one per target kind.
11. **0.7.0, alone.**
