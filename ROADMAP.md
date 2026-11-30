# Roadmap

Status is as of v0.7.0 (hyperlinks and bookmarks). It comes from the README and the public API in `core/src/lib.rs`. Order is by priority and dependency, not by date.

| Priority | Capability | Strategic value | Status | Main gap |
|---|---|---|---|---|
| P0 | Text, tables, images and pagination | Core document generation | Done | Wrapped text and tables with a repeating header row. RGB, gray and JPEG images. Page break and 10000-page cap. Page size and margins are fixed (A4, 50 pt). Only JPEG is accepted as a compressed image format. |
| P0 | Fonts, Unicode and font embedding | Essential for production | Done in v0.3.0 | `add_font` takes a TrueType font and embeds a subset with a `ToUnicode` map, in the Rust core, the C ABI and all five wrappers (design: `docs/design/fonts.md`, decisions: `docs/design/decisions.md`). Open: no text shaping (kerning, ligatures, bidirectional text, complex scripts), no CFF/OpenType, no custom fonts in tables, and the vendored Arlington models do not cover CID fonts. |
| P0 | Thread-safe concurrent document generation | Scalability | Met by design | The library is thread-safe, but a `Document` or `Table` is one-per-thread (see the README Threading section). Remaining work is proof, such as a concurrent stress test per wrapper, not new features. |
| P0 | Memory and resource limits | Operational reliability | Done in v0.4.0 | Each document has caller-configurable limits for pages, content bytes (page content, image data and font files together), table columns, fonts and font file bytes, in the Rust core, the C ABI (`pdfgen_doc_set_limit`, `pdfgen_doc_get_limit`) and all five wrappers (design: `docs/design/limits.md`). The defaults are the old fixed values and also the ceilings (10000 pages, 256 MiB, 256 columns, 64 fonts, 16 MiB per font file), so a limit can be lowered but not raised past its default. Set limits before `add_font`. The content cap now holds for text to the byte. The JPEG limit of 100 Mpx stays fixed. |
| P1 | Headers, footers and page numbering | Business documents | Done in v0.7.0 (built as 0.6.0, never tagged) | Up to three one-line texts in a header band and three in a footer band, with `{page}` and `{pages}`, a font and size per band, a first page number and an option to skip the first page, in the Rust core, the C ABI (`pdfgen_doc_set_page_text`, `pdfgen_doc_set_page_band_style`, `pdfgen_doc_set_page_numbering`) and all five wrappers (design: `docs/design/headers-footers.md`). Open: one line per slot, text only, no odd/even or per-section content, and the bands are not marked as artifacts (that belongs to tagged PDF). |
| P1 | Hyperlinks and PDF bookmarks | Professional documents | Done in v0.7.0 | A text block or an image can be a link to an `http`, `https` or `mailto` address or to an anchor of the same document, and a document can carry nested bookmarks (levels 1 to 8) that open the outline panel, in the Rust core, the C ABI (`pdfgen_doc_add_anchor`, `pdfgen_doc_add_bookmark`, `pdfgen_doc_link_last`) and all five wrappers (design: `docs/design/links-bookmarks.md`). Open: a link covers a whole block (no part of a text, no table cells, headers or footers), nothing is drawn so a link has no colour or underline, no links to a page number, a rectangle or another file, and links and bookmarks are not tagged for PDF/UA. |
| P1 | SVG support | Richer graphics | Not started | There are no vector drawing primitives yet. SVG should be built on those. |
| P1 | Metadata and document properties | Enterprise requirements | Done in v0.5.0 | Title, author, subject, keywords, creator, producer, language, creation date and modification date, in the Rust core, the C ABI (`pdfgen_doc_set_metadata`) and all five wrappers (design: `docs/design/metadata.md`). Text and dates go to an XMP stream; the Info dictionary holds only `/CreationDate` and `/ModDate`; the language is also the catalog `/Lang`. A document that sets nothing renders as before, and no value comes from the clock. Open: no getter in the C ABI or the wrappers (Rust has `Document::metadata()`), no PDF/A identification in the XMP, and no custom keys or XMP schemas. |
| P2 | PDF/A support | Archiving | Not started | Added fonts are embedded, but the four built-in faces never are, so a PDF/A document would need an added font for every text block, or the built-ins embedded. The XMP stream exists now (metadata), but it carries no PDF/A identification, and the Info dictionary would have to go. It also needs a colour profile. |
| P2 | PDF/UA accessibility | Accessibility compliance | Not started | Needs a tagged structure tree. The document language exists now (catalog `/Lang`, from metadata). Added fonts write a `ToUnicode` map; the built-in faces write none and rely on their WinAnsi encoding. |
| P2 | Annotations and interactive forms | Advanced documents | Not started | Reuses the link-annotation work from hyperlinks. Forms add AcroForm and appearance streams. |
| P3 | HTML/CSS rendering adapter | Broader developer adoption | Not started | Sits on top of everything else: fonts, layout, images, SVG, links. |

## Suggested order

1. **Headers/footers and page numbers, then hyperlinks and bookmarks: both done.** Links exist, so annotations can build on them. Metadata is done and unblocks PDF/A.
2. **SVG.** Needs vector drawing primitives first.
3. **PDF/A, then PDF/UA, then annotations and forms.**
4. **HTML/CSS adapter.** Depends on nearly everything above.

## Cost of a feature

Every public API change touches all 7 ABI sites (`ffi/src/lib.rs`, `ffi/include/pdfgen.h`, and the .NET, Node.js, Python, Java and Go declarations) and updates the five wrappers. See `AGENTS.md`. Batching small API additions into one release saves effort.
