# Roadmap

Status is as of v0.2.2. It comes from the README and the public API in `core/src/lib.rs`. Order is by priority and dependency, not by date.

| Priority | Capability | Strategic value | Status | Main gap |
|---|---|---|---|---|
| P0 | Text, tables, images and pagination | Core document generation | Done | Wrapped text and tables with a repeating header row. RGB, gray and JPEG images. Page break and 10000-page cap. Page size and margins are fixed (A4, 50 pt). Only JPEG is accepted as a compressed image format. |
| P0 | Fonts, Unicode and font embedding | Essential for production | Implemented, not yet released | `add_font` takes a TrueType font and embeds a subset with a `ToUnicode` map, in the Rust core, the C ABI and all five wrappers (design: `docs/design/fonts.md`, decisions: `docs/design/decisions.md`). Open: no text shaping (kerning, ligatures, bidirectional text, complex scripts), no CFF/OpenType, no custom fonts in tables, and the vendored Arlington models do not cover CID fonts. |
| P0 | Thread-safe concurrent document generation | Scalability | Met by design | The library is thread-safe, but a `Document` or `Table` is one-per-thread (see the README Threading section). Remaining work is proof, such as a concurrent stress test per wrapper, not new features. |
| P0 | Memory and resource limits | Operational reliability | Partial | Hard-coded limits: 256 MiB of page content plus image data, 10000 pages, 256 columns, JPEG up to 100 Mpx. Missing: caller-configurable limits. The content cap can still be overshot by about one line. |
| P1 | Headers, footers and page numbering | Business documents | Not started | No API. "Page N of M" needs a pass that knows the total page count. |
| P1 | Hyperlinks and PDF bookmarks | Professional documents | Not started | No API. Needs link annotations and an outline tree. |
| P1 | SVG support | Richer graphics | Not started | There are no vector drawing primitives yet. SVG should be built on those. |
| P1 | Metadata and document properties | Enterprise requirements | Not started | No API for title, author or dates. The cheapest P1 item. |
| P2 | PDF/A support | Archiving | Not started | Blocked by fonts: PDF/A requires every font to be embedded. It also needs XMP metadata and a colour profile. |
| P2 | PDF/UA accessibility | Accessibility compliance | Not started | Needs a tagged structure tree, Unicode text mapping and document language. Depends on fonts and metadata. |
| P2 | Annotations and interactive forms | Advanced documents | Not started | Reuses the link-annotation work from hyperlinks. Forms add AcroForm and appearance streams. |
| P3 | HTML/CSS rendering adapter | Broader developer adoption | Not started | Sits on top of everything else: fonts, layout, images, SVG, links. |

## Suggested order

1. **Fonts, Unicode and embedding, plus configurable limits.** The biggest P0 gap. PDF/A, PDF/UA and the HTML/CSS adapter cannot ship without it.
2. **Metadata, headers/footers and page numbers, then hyperlinks and bookmarks.** Metadata is small and unblocks PDF/A. Links must exist before annotations.
3. **SVG.** Needs vector drawing primitives first.
4. **PDF/A, then PDF/UA, then annotations and forms.**
5. **HTML/CSS adapter.** Depends on nearly everything above.

## Cost of a feature

Every public API change touches all 7 ABI sites (`ffi/src/lib.rs`, `ffi/include/pdfgen.h`, and the .NET, Node.js, Python, Java and Go declarations) and updates the five wrappers. See `AGENTS.md`. Batching small API additions into one release saves effort.
