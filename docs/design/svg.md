# Design note: SVG support

Status: implemented, unreleased (after v0.7.0; the note proposes 0.8.0). Written against v0.7.0: `core/src/lib.rs`, `ffi/src/lib.rs`. The owner approved all twelve proposals in "Decisions"; where the code differs from this text, `docs/design/decisions.md` (decisions 49 to 51) says how.
Roadmap item: P1, "SVG support" (see `ROADMAP.md`). Its stated gap is "no vector drawing primitives yet; SVG should be built on those". This note builds the primitives as an internal layer and exposes only SVG (decision 1).

## Problem

pdfgen draws text, tables and raster images. It cannot draw a line, a filled shape, a chart or a logo that is a vector file, and its only colour is the grey of a table header (`0.9 g`).

Facts about the current code that shape the design (`core/src/lib.rs`):

- A document is a list of `Block`s laid out top to bottom at x = `MARGIN` (50 pt) on fixed A4 pages. `Layout::image` is the model for a drawn block: the caller gives a width in points, the height follows the aspect ratio, the block is scaled down to fit the text area, moves to a new page when it does not fit, and leaves 8 pt below it.
- A page's content stream is plain text appended through `Layout::room`, so `Limits::max_content_bytes` already bounds anything an SVG writes. Page objects list all four built-in fonts on every page (`/F1` to `/F4`), so text in an SVG needs no new resource. The only per-page resources today are fonts and image XObjects.
- Anchors, bookmarks and links (v0.7.0) attach to blocks and resolve to the top of the next content; a new drawn block must take part in that.
- Every number written to a content stream must stay inside +-32767 (`MAX_COORD`, ISO 32000-2 Annex C).
- `core/tests/common/content.rs` already knows the path, clip, colour, `q`/`Q` and `cm` operators and checks the graphics-object state machine, so drawing code is checked from the first test. `core/tests/arlington/` has no model for `ExtGState`.
- Untrusted input already has a pattern: a hostile JPEG is parsed once, at `Image::jpeg`, against fixed constants (`MAX_JPEG_PIXELS`), and fails with a typed error. A TrueType font is parsed by a small hand-written, bounds-checked module (`core/src/truetype.rs`) because a dependency failed `cargo deny` (decision 1 of `docs/design/decisions.md`). Wrappers have no third-party runtime dependencies.

## Goals

1. A caller can add an SVG document, as bytes, as a block with a width in points; it is drawn as vector graphics in the PDF, not rasterised.
2. A useful, well-defined subset of SVG 1.1 renders correctly: basic shapes, paths with every command, fill and stroke with their usual properties, `transform`, `g`, `use`, simple text, colours and fill/stroke opacity.
3. Anything outside the subset fails at once with `Error::BadSvg` naming the feature and the line, never a silently wrong picture.
4. Hostile input is bounded: no entity expansion, no external reference, no unbounded memory, CPU or recursion, and the output obeys the content cap.
5. A document without an SVG renders byte-identical to v0.7.0 (`builtin_golden.rs` holds).
6. The same control exists in the Rust core, the C ABI and all five wrappers, with one new ABI function.
7. An SVG block can be a link target, an anchor or bookmark can point at it, and the block is placed like an image.

## Non-goals

- A public drawing API (rectangles, lines, colours in Rust or the C ABI). Callers who want a shape write one line of SVG. See decision 1.
- Patterns, markers, masks, filters, `image`, `symbol`, `switch`, `foreignObject`, scripts, animation, `style` sheets and CSS selectors, nested `svg`, `a` (links inside an SVG), `tspan` and `textPath`. Each is rejected by name, not ignored. Clip paths (section 5a) and gradients (`docs/design/svg-gradients.md`) are done.
- Group opacity that needs a transparency group (`opacity` on a group, or on a shape that is both filled and stroked).
- Text in an added font, bidirectional or shaped text, italic (the four built-in faces have no oblique), letter and word spacing, `textLength`.
- Colour management: all colour is `DeviceRGB`. No CMYK, ICC profile or spot colour.
- PDF/A and PDF/UA conformance of the output (transparency and untagged vector content; see `ROADMAP.md`).
- `%`, `em` and `ex` units, `vector-effect`, `paint-order`, `shape-rendering` (accepted and ignored: it is a hint), `overflow` other than the default (hidden).
- Rendering identical to a browser to the pixel. Geometry is exact; anti-aliasing and rasteriser differences are the viewer's.

## Design

### 1. Where the code lives

`core/src/lib.rs` is already 2300 lines, so the SVG code is a directory of small, separately testable modules, as `truetype.rs` is:

| Module | Job |
|---|---|
| `svg/xml.rs` | A strict XML subset parser into an arena of elements |
| `svg/value.rs` | Numbers with units, colours, `transform` lists, `stroke-dasharray`, `style` declarations |
| `svg/path.rs` | Path data into move, line, cubic and close segments; arcs become cubics |
| `svg/build.rs` | The element tree into a display list: inheritance, `use`, shapes, text, limits |
| `svg/emit.rs` | A display list into content-stream operators |
| `svg/mod.rs` | `Svg`, `Svg::parse`, the constants |

The display list (`Vec<Item>`, each a transform, a style and a path or a text run) is the internal vector layer. Nothing outside `svg/` names it.

### 2. The accepted XML

A well-formed, UTF-8 document with one root `svg` element. The parser is not a general XML parser:

- A `<!DOCTYPE` anywhere is `BadSvg`: no entity declarations, no external subset, so no entity expansion and nothing to fetch. The five predefined entities and numeric references (`&#65;`, `&#x41;`) are accepted in attribute values and text; any other `&name;` is an error.
- Accepted and skipped: the `<?xml ... ?>` declaration (an `encoding` other than UTF-8 is an error; a UTF-8 BOM is allowed; UTF-16 is an error), other processing instructions, comments, `title`, `desc` and `metadata` (with their subtrees), and any element or attribute whose namespace prefix is not SVG's or `xlink`'s (editor data such as `sodipodi:` and `inkscape:`).
- `xmlns` must be absent or `http://www.w3.org/2000/svg`; `xmlns:xlink` is accepted. A mismatched or unclosed tag, a repeated attribute, an attribute without a quoted value, or text outside the root is an error.
- Elements nest at most `MAX_SVG_DEPTH` (32) deep. The parser is iterative or depth-bounded, so a deep document cannot overflow the stack.
- `id` values are unique; a repeat is an error.
- A reference (`href`, `xlink:href`) is accepted only on `use`, and only as `#id`. Any other value is an error, so an SVG can never make pdfgen read a file or open a connection.

Every error message carries a line number and names the element or attribute.

### 3. The accepted SVG

| Area | Accepted |
|---|---|
| Elements | `svg` (root only), `g`, `defs`, `use`, `rect` (with `rx`, `ry`), `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`, `text` |
| `use` | `href="#id"` to a drawable element or `g`, with `x` and `y`; the target may be in `defs`; a cycle, or an expansion deeper than `MAX_SVG_DEPTH`, is an error |
| Units | A number, or a number with `px`, `pt`, `pc`, `mm`, `cm` or `in` (1 px = 0.75 pt). On the root `width` and `height` only; elsewhere all lengths are user units |
| Presentation | `fill`, `stroke`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `fill-rule`, `fill-opacity`, `stroke-opacity`, `opacity`, `color`, `display` (`none` skips the subtree), `font-family`, `font-size`, `font-weight`, `text-anchor`, as attributes or in `style="a:b;c:d"`; a `style` declaration beats an attribute; all inherit as SVG 1.1 says |
| Colour | `#rgb`, `#rrggbb`, `rgb(r,g,b)` with integers or percentages, the 147 SVG colour keywords, `none`, `currentColor`. `url(#id)` names a gradient (`docs/design/svg-gradients.md`); any other `url(...)` is an error |
| `transform` | `matrix`, `translate`, `scale`, `rotate(a [cx cy])`, `skewX`, `skewY`, a list of them |
| Viewport | `viewBox`, `width`, `height`, `preserveAspectRatio` (`none`, or any alignment with `meet` or `slice`; default `xMidYMid meet`). The root needs a `viewBox`, or both a `width` and a `height` |
| Path data | `M m L l H h V v C c S s Q q T t A a Z z` with implicit repeats, optional separators (`a1 1 0 00.5.5`) and arc flags without separators; an error in the data is an error, not "render up to it" |
| Text | One `text` element with character data, `x`, `y`, `font-size`, `font-family`, `font-weight`, `text-anchor`, `fill`. `font-family` is mapped by its first known name: `monospace`, `courier` and `courier new` to Courier; anything else to Helvetica. `font-weight` of `bold` or 600 and up selects the bold face. Characters outside WinAnsi become `?`, as in body text. A stroked text is an error |
| Opacity | `fill-opacity` and `stroke-opacity` on any element. `opacity` below 1 is accepted on a shape that paints only a fill or only a stroke (then it equals the matching `-opacity`) and is an error otherwise |
| Clipping | `clipPath` (one `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon` or `path`; `transform`, `clip-rule`, `clipPathUnits="userSpaceOnUse"`) and `clip-path="none"` or `url(#id)` on a shape, `g`, `use` or `text`. See section 5a |

Anything else is `BadSvg`: `style`, `image`, `filter`, `mask`, `pattern`, `marker`, `symbol`, `switch`, `foreignObject`, `script`, `a`, `tspan`, `textPath`, `animate*`, `set`, a nested `svg`, and a property value outside the table (`fill="url(#g)"`, `stroke-width="2em"`, `stroke-width="-1"`). An unknown attribute that has no effect on rendering (`class`, `data-*`, `aria-*`, `role`, `focusable`, `xml:space`) is ignored.

### 4. Geometry

- **Box.** The block is `width` points wide and `width * H / W` high, where `W` and `H` are the root `width` and `height` in points, or the `viewBox` size when they are absent. A box wider than the text area, or taller than a page's text area, is scaled down as an image is. A side that underflows to zero is `Error::BadDimension` (as for an image).
- **Mapping.** The `viewBox` is mapped into the box by `preserveAspectRatio`. The y axis is flipped once, in the first `cm`, so every path is written in SVG user coordinates and read back as written.
- **Clipping.** The box is a clip (`re W n`): SVG's root has `overflow: hidden`, and an unclipped shape could draw over text or run off the page.
- **Arcs** are converted to cubic Béziers in segments of at most 90 degrees; the endpoint-to-centre conversion follows SVG 1.1 appendix F.6, including radius scaling when the radii are too small. `circle`, `ellipse` and rounded `rect` use the same four-cubic form.
- **Numbers.** Written with at most 4 decimals, trailing zeros trimmed, by one function, so output is deterministic. A matrix entry (every `cm`) is written with six significant digits instead (at least 4 and at most 12 decimals), so `scale(0.00001)` survives; an element whose matrix would be singular once written is `BadSvg` ("singular"), as is a `stroke-dasharray` whose entries all write as `0` (each below 0.00005) and a `font-size` that writes as `0`. Every number written, including each element's matrix, must be finite with an absolute value of at most 32767, or the SVG is `BadSvg` ("coordinate out of range").

### 5. What `render` writes

An SVG block writes inline into the page content stream; there is no form XObject and no new object, except for opacity:

```
q  a b c d e f cm            % the box: viewBox mapping and the y flip
x y w h re W n               % clip to the viewport
  q  a b c d e f cm          % one element's transform (only if not the identity)
     r g b rg  r g b RG      % only the colours the element paints
     w w  1 J  1 j  10 M  [3 2] 0 d   % only what differs from the PDF default
     /GS1 gs                 % only if an opacity is not 1
     m l c h ...             % the path
     f* | f | S | B | B*     % by fill, stroke and fill-rule
  Q
Q
```

- Inheritance is resolved when the display list is built, so each element is self-contained and the operators carry no state out of their own `q`/`Q`.
- A shape that paints neither fill nor stroke writes nothing. A zero-length stroked segment follows SVG: a round or square cap draws a dot, a butt cap draws nothing.
- Text under the y flip would be mirrored, so it is written with a flipped text matrix: `BT /F1 12 Tf 1 0 0 -1 x y Tm (text) Tj ET`. `text-anchor` is applied by measuring with the same widths layout uses (`Font::text_width`).
- **Opacity** uses `ExtGState` (`/ca` for fill, `/CA` for stroke). Distinct pairs are numbered `/GS1`, `/GS2`, ... in order of first use; a page's `/Resources` lists only the ones it uses (as it does for images), and the objects are numbered after the outline items so no existing id moves. At most 256 distinct pairs per document; more is `TooLarge`. A document with no opacity has no `ExtGState` and a byte-identical page dictionary.
- Every append goes through `Layout::room`, so the content cap holds and `TooLarge` is the failure. An item is handed over in pieces of about 64 KiB, so the check runs as a long path is written and one element never buffers more than a piece, however long its path is.
- A page break between two blocks cannot split an SVG: it is one block, placed on a page that has room for its height or on a new page, as an image is.

### 5a. Clip paths

Added after the first release of the SVG note; the owner chose clip paths as the next follow-up. A `clipPath` is resolved when the display list is built, so a clipped item is still self-contained: it carries the clip regions in force (`Item::clips`, outermost first), each a path already mapped to the root user space and a rule.

```
q
  <clip path, root user space>  W n      % one per clip, outermost first; W* n for clip-rule evenodd
  a b c d e f cm                          % the item's own transform, so the clip is not moved by it
  ...                                     % the item as in section 5
Q
```

- **Exact only.** PDF's `W n` intersects the clip with one path, so one shape is exact. A union of shapes cannot be written as one path (opposite windings cancel under the non-zero rule), and an approximation would be silent wrongness, so a `clipPath` with two shapes is `BadSvg`, and so are `text`, `use`, `objectBoundingBox` units, and a `clip-path` on a `clipPath` or on its shape. An intersection of several clips is exact, and comes from nesting `clip-path` on elements.
- **User space.** The clip is in the user space of the element that references it: the element's `transform` is part of it, and so is a `use`'s `x`/`y` (SVG's generated `g` carries them). The clipPath's own `transform` and its shape's `transform` map the shape into that space.
- **No area hides.** A `clipPath` without a shape, or whose shape renders nothing, clips everything: the items below are not written (SVG says the same).
- **Limits.** A clip's segments count against `MAX_SVG_SEGMENTS` where it is referenced, and again for every item that writes it, so a clip cannot multiply the output beyond the budget. Written numbers keep the +-32767 rule: a clip that falls outside it in the referencing element's space is `BadSvg` naming `clip-path`.
- **No new PDF object or resource**, no ABI change, no wrapper change: a clip is operators in the content stream. Clip paths do not use transparency, so PDF/A and PDF/UA are unaffected.
- **Precision.** A clip is written in the root user space with the usual 4 decimals, while an item's own matrix keeps six significant digits. In a root space far below 1 unit across (a `viewBox` of 0.01 scaled up) a clip edge can sit about 1 % off, and an extent under 0.00005 collapses; a caller with such a file should scale the `viewBox` up.
- **Shape ids.** The shape of a `clipPath` may not carry an `id` (put it on the `clipPath`): the shape is not a drawable element, so a reference to it could only fail.

### 6. Limits

Fixed constants, enforced by `Svg::parse` before any document exists (as `MAX_JPEG_PIXELS` is), and no new `Limits` field (decision 7):

| Constant | Value | Bounds |
|---|---|---|
| `MAX_SVG_BYTES` | 8 MiB | The input |
| `MAX_SVG_DEPTH` | 32 | Element nesting and `use` nesting |
| `MAX_SVG_ELEMENTS` | 100 000 | Elements after `use` expansion, so a `use` of a `use` of a `g` cannot multiply a few hundred bytes into millions of shapes |
| `MAX_SVG_SEGMENTS` | 1 000 000 | Path segments after `use` expansion and arc splitting, so parse-time memory stays near 30 MB. Every shape element (`rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`) is checked against what is left |
| `MAX_SVG_TEXT_BYTES` | 1 MiB | Bytes of drawn text after `use` expansion, so one long `text` used many times is not copied and measured each time (the items share one string) |
| `MAX_DOCUMENT_SVG_ELEMENTS` | 1 000 000 | Elements after `use` expansion in all the SVGs of one document together, counted per block (one `Svg` added twice counts twice). Added in the release after 0.8.2 |
| `MAX_DOCUMENT_SVG_SEGMENTS` | 10 000 000 | Path segments after `use` expansion in all the SVGs of one document together, counted the same way |
| `MAX_DOCUMENT_SVG_CLIP_SEGMENTS` | 2 000 000 | Clip-path segments after `use` expansion in all the SVGs of one document together: a clip is held again, moved into the root coordinates, for every element it clips, at 56 bytes a segment, where the uses of a path share one copy. These are in the path segments above too |
| dash array | 32 entries, sum above 0, no negative entry, at least one entry of 0.00005 or more | `stroke-dasharray` |

The display list is built with these counters, so a bomb fails during the build, not after allocating it. The content written at `render` is bounded by `max_content_bytes`, a limit the caller can lower. The limits of one SVG do not bound a document of many, though: an SVG under 1 KB that stays inside them holds about 7.5 MiB as a display list (32 768 shapes at about 240 bytes), so `try_add_svg`, `add_html` (an inline `<svg>`, a `data:` image and each `<hr>`) and `pdfgen_doc_add_svg` also keep the SVGs of a document under the three document-wide totals. The totals are fixed, not tied to `max_content_bytes`: that limit counts output bytes, and a shape holds about 240 bytes in memory against some 40 to 80 written per shape (measured on the bomb), so a lowered limit would have refused documents that render. What a document holds at the totals is bounded, not small: an item is 240 bytes (96 more with a gradient fill and stroke, 8 per level of clip in force), a clip segment or a path segment 56 bytes, so up to about 320 MiB of items, 107 MiB of clips and 534 MiB of path data (10 000 000 segments): about 1 GiB at most. That is an estimate from those sizes, and the parts compete for the same segments. A document built to reach the elements and clips totals at once was measured at about 750 MiB before the item list was shrunk to fit.

### 7. Rust API

```rust
/// A parsed SVG: an immutable display list. Cloning shares it.
#[derive(Debug, Clone)]
pub struct Svg { /* Arc of the display list and the box size */ }

impl Svg {
    /// Fails with `Error::BadSvg` (message with a line number) for malformed XML, a feature outside the
    /// subset, or a limit.
    pub fn parse(data: &[u8]) -> Result<Svg, Error>;
    /// The size of the root viewport in points (before the block's own width scales it).
    pub fn width(&self) -> f32;
    pub fn height(&self) -> f32;
}

pub enum Block {
    // existing variants unchanged
    /// `width` in points; the height follows the aspect ratio.
    Svg { svg: Svg, width: f32 },
}

impl Document {
    pub fn add_svg(&mut self, svg: Svg, width: f32) -> &mut Self;
    /// Like `add_svg`, unless the SVGs of the document would pass the document-wide totals: `Error::BadSvg`,
    /// the document unchanged.
    pub fn try_add_svg(&mut self, svg: Svg, width: f32) -> Result<(), Error>;
}
```

One new `Error` variant, `BadSvg(String)`, which, like `BadLink`, breaks an exhaustive `match` on `Error` and `Block`; this is a minor release. `link_last` now also accepts an SVG block (it said "text or image"). `render` checks `width` as it does an image's (`check_dim`, finite and positive).

### 8. C ABI

One function, parsed at the call as `pdfgen_doc_add_image_jpeg` is:

```c
int32_t pdfgen_doc_add_svg(PdfgenDoc *doc, const uint8_t *data, size_t len, float width_pt);
```

`data` is UTF-8 SVG text, not NUL-terminated, copied by the parser (nothing keeps a pointer). Errors: NULL doc, or NULL `data` with `len` above 0, `PDFGEN_ERR_NULL`; `width_pt` not finite and above 0 `PDFGEN_ERR_ARG`; an SVG the core rejects `PDFGEN_ERR_CORE` with the message (line number and feature) in `pdfgen_last_error()`, and the document unchanged. All seven ABI sites change (`tools/abi-check.py`), and the export stays inside `catch_unwind`.

### 9. Wrappers

| Wrapper | Shape |
|---|---|
| .NET | `AddSvg(byte[] data, float widthPt)` and `AddSvg(string svg, float widthPt)` |
| Node.js | `addSvg(dataOrString, widthPt)` for a `Buffer`, `Uint8Array` or string |
| Python | `add_svg(data: bytes \| str, width_pt)` |
| Java | `addSvg(byte[] data, float widthPt)` and `addSvg(String svg, float widthPt)` |
| Go | `AddSvg(data []byte, widthPt float32) error` and `AddSvgString(svg string, widthPt float32) error` |

A string is encoded as UTF-8 and passed as bytes. Each wrapper returns the document where `addImage…` does and raises its error type with the native message. The existing `link_last…` methods work on an SVG block with no change to the wrappers.

## Testing

- **Unchanged defaults:** `builtin_golden.rs` and the whole suite pass untouched; a document with no SVG renders byte-identical to v0.7.0.
- **XML:** well-formed and malformed documents; the five entities and numeric references; a DOCTYPE with an entity ("billion laughs"), an external entity and an external DTD all rejected; UTF-16, a non-UTF-8 `encoding`, a BOM; duplicate attributes and ids; depth 32 and 33; foreign-namespace elements skipped with their subtrees; an `href` that is a URL or a file path rejected.
- **Values:** every number form (`1`, `.5`, `-.5e-2`, `1e3`, `1.2.3` in a list), units, all colour forms and the 147 keywords (by count and by spot values), `transform` lists, `style` precedence, inheritance through `g` and `use`.
- **Path data:** every command in absolute and relative form, implicit repeats, `S`/`T` reflection, arc flags without separators, an error mid-data, zero-length segments with each cap, and arcs: for random radii and endpoints the converted cubics start and end exactly and stay within 0.01 pt of the exact ellipse at the 90-degree midpoints.
- **Geometry from the content stream:** with `lopdf`, every viewBox and `preserveAspectRatio` variant gives the expected box matrix and clip; the y flip; scaling down to the text area; a tall SVG moved to a new page; the 8 pt gap; an anchor, a bookmark and a link on an SVG block resolve to its top and its box.
- **Pixels:** each case below is rasterised with Ghostscript at a fixed resolution and a few pixels are read back: a red square at the expected pixel (catches a flipped y), an even-odd hole against a non-zero fill, a stroke's width and cap, a dash gap, a translated and a rotated group, `slice` clipping, the viewport clip (nothing drawn outside the box), text at `middle` and `end` anchors, fill and stroke opacity (a known blend value). CI installs `ghostscript`; the tests fail, not skip, when `PDFGEN_REQUIRE_GS=1` (set in CI) and it is missing (decision 8).
- **Rejection:** one test per rejected element and property, each with the message naming it and a line number; opacity on a filled and stroked group; stroked text; a `url(#g)` paint.
- **Hostile input:** a `use` chain that would expand to 10^9 elements fails at `MAX_SVG_ELEMENTS` quickly; a `use` cycle; a 8 MiB path of one-byte-apart segments fails at `MAX_SVG_SEGMENTS`, and so does every shape element after a path that spent the whole budget; a 4 MiB `text` used 49 000 times fails at `MAX_SVG_TEXT_BYTES` without being copied; 49 000 empty `defs` in a group used 49 000 times is not quadratic (`defs` below a drawing element are taken out of its children in the first pass and only supply ids); a 600 000-cubic path with transparency and a stroke is written in chunks under a lowered `max_content_bytes`, so its buffer stays small; huge and tiny numbers (`1e39`, `1e-39`); a dash array, font size or matrix that rounds to zero; NaN spellings; 33 dashes; a 1 MB attribute. Each finishes within a time budget and under a memory ceiling the test sets.
- **Mutation fuzz:** `core/tests/fuzz.rs` gains an SVG generator (valid documents from the subset) and a byte-mutation pass over them: no panic, no hang, and every success is a valid PDF (`qpdf`, Arlington and content checks on a sample).
- **Limits:** a small `max_content_bytes` fails an SVG with `TooLarge` without the page buffer passing the cap; 256 and 257 distinct opacity pairs.
- **Determinism:** two renders equal; a clone shares the display list.
- **External checkers:** every test PDF goes through `qpdf --check`, the Arlington model and the content-stream checker, which needs the models in decision 3.
- **C ABI and wrappers:** add an SVG, bad data, NULL and invalid input, width 0 and NaN, an SVG over 8 MiB; in each wrapper an SVG renders and the bytes hold the path operators; a rejected SVG raises with the message.
- **Docs:** README section (the supported subset as a table, the rejected list), ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S0 | Vendor the Arlington models `GraphicsStateParameterMap` and `GraphicsStateParameter` (owner approval, decision 3); add `ghostscript` to the CI jobs that run Rust tests and set `PDFGEN_REQUIRE_GS=1` | `external_pdfs` accepts a page with an `ExtGState`; CI has `gs` |
| S1a | `Svg::parse`: `xml.rs`, `value.rs`, `path.rs`, `build.rs` into the display list, with the constants and their tests. `xml.rs`, `value.rs` and `path.rs` are independent once the display-list types are agreed | The parser tests and the hostile-input tests pass; no PDF yet |
| S1b | `emit.rs`, `Block::Svg`, `Document::add_svg`, layout, opacity resources, `Error::BadSvg`, `link_last` on SVG, pixel and geometry tests, fuzz | Core tests pass, defaults byte-identical |
| S2 | C ABI, header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README, roadmap, decision log | Docs match behaviour |

It adds a public type, a `Block` variant and an `Error` variant, so it is a minor release: 0.8.0.

## Risks

- **A security-sensitive parser.** XML and path parsing of untrusted input is where a hand-written parser goes wrong. The mitigations are the subset (no DOCTYPE, no references), the fixed constants, the counters that run during the build, an iterative or depth-bounded walk, and the mutation fuzz. A `security-reviewer` pass is required for S1a, and the parser modules should not use `unsafe`.
- **Silent wrongness is the main quality risk, loud failure the main usability risk.** Strict rejection (decision 2) means many real-world SVGs, which carry masks, filters or a `style` sheet, are refused. The messages say which feature, so a caller can simplify the file. Clip paths (section 5a) and linear and radial gradients (`docs/design/svg-gradients.md`) are done.
- **Pixel correctness has no oracle in `qpdf` or Arlington.** The y flip, the viewBox mapping and arcs are exactly what a structure check cannot see, hence the Ghostscript tests. They depend on one rasteriser, so a failure may be Ghostscript's; the asserted pixels are chosen well away from anti-aliased edges.
- **Fidelity.** Text uses the four built-in faces, so a logo with a custom font draws in Helvetica; an author cannot ask for another face. `font-style: italic` is ignored (and not an error, because failing every italic caption would be unusable): this is the one place a feature is dropped silently, and the README says so.
- **Document size.** One `q`/`Q` and a few colour operators per element; an SVG of 100 000 shapes writes a few MB, bounded by the content cap and compressed by deflate.
- **Transparency and PDF/A.** Opacity writes `ca` and `CA`. PDF/A-1 forbids transparency; when PDF/A arrives, a document with opacity needs a rule (reject, or flatten).
- **A new `Error` variant and `Block` variant** break exhaustive `match`, as before.
- **Coordinates near the limit.** The 32767 rule can reject a valid but large SVG (a map in metres). A caller can rescale the file; the message names the element.

## Decisions

Each was an open question with a proposal; the owner approved all twelve as proposed. The implementation's departures are in `docs/design/decisions.md` (decision 50): the clip in section 5 is written in page coordinates before the `cm`, a translucent shape that is filled and stroked is two painting operations, and a length outside the root may carry a unit.

1. **The vector layer is internal; only SVG is public.** Each public drawing function costs seven ABI sites and five wrappers for a permanent API, and an SVG string already gives a caller every shape. Rejected: a public `draw_rect`/`draw_line`/colour API now. The roadmap can add primitives later if the HTML/CSS adapter needs borders and backgrounds, built on the same display list.
2. **Strict: an unsupported feature is `BadSvg`, not ignored.** It matches "errors instead of broken PDFs". Rejected: a lenient mode that drops what it cannot draw, which produces a wrong picture with no signal; a `lenient` option can be added later without breaking this.
3. **Vendor Arlington models, with approval.** `core/tests/arlington/` has no model for `ExtGState`. Proposal: approve vendoring `GraphicsStateParameterMap` and `GraphicsStateParameter` unmodified, with `SOURCE.txt` updated, as slice S0 (the keys written, `Type`, `ca` and `CA`, link to no further model). The alternative is to leave opacity out of 0.8.0 and reject `fill-opacity` and `stroke-opacity`, which needs no new model but refuses many real files.
4. **Opacity is in the first release, restricted to what is exact** (`fill-opacity`, `stroke-opacity`, and `opacity` on a shape that paints one of them). A transparency group needs a form XObject and its own models.
5. **`text` is in the first release, with the four built-in faces.** Charts and diagrams are mostly shapes plus labels; without text they cannot be used. Rejected: leave text out (the common case fails), and added fonts (a `font-family` cannot name a handle; needs an API).
6. **All 147 SVG colour keywords**, not only the CSS2 sixteen. It is a table and a count test, and a file using `steelblue` should not fail.
7. **Fixed constants, no `Limits` field,** as for JPEG. Rejected: a `Limits` field, which adds a limit id to the C ABI and five wrappers for a parse-time bound; the render-time output is already under `max_content_bytes`.
8. **Pixel tests with Ghostscript in CI.** Proposal: install `ghostscript` in the Rust job, set `PDFGEN_REQUIRE_GS=1` there, and let local runs skip with a printed notice when `gs` is absent. Rejected: no pixel tests (a flipped y would pass every structural check), and a pure-Rust rasteriser dependency (breaks the dependency policy).
9. **One ABI function that parses at the call,** so a rejected SVG is reported where the caller added it and the message reaches `pdfgen_last_error()`. Rejected: a handle type for a parsed SVG (a lifecycle and five wrapper classes for no gain, since each block owns its own copy anyway).
10. **`link_last` accepts an SVG block.** The whole box is the link rectangle, as for an image.
11. **1 px = 0.75 pt** for `width`/`height` attributes with units, as CSS defines it; unitless user units in the viewBox are scaled by the box, so only the aspect ratio of a viewBox-only SVG matters.
12. **0.8.0, alone.**
