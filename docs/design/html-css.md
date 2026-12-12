# Design note: HTML/CSS adapter

Status: implemented, unreleased (after v0.7.0) (written against v0.7.0; it assumes the SVG, PDF/A, PDF/UA and annotations/forms work of the other notes has landed). The owner approved the proposals in "Decisions" in advance ("I accept your recommendations along the way"); where the code differs from this text, `docs/design/decisions.md` (decisions 54 and 55) says how.
Roadmap item: P3, "HTML/CSS rendering adapter" (see `ROADMAP.md`), which "sits on top of everything else: fonts, layout, images, SVG, links".

Revised after v0.8.3 to match the code: the per-block text styling (colour, alignment, underline and strike-through, letter spacing, line height), the italic faces and the Times family, and the extra inline elements were added after this note was first written. The text below describes the code as it is now; decisions 10 and 11 say what changed and why. The README section "HTML and CSS" is the user-facing statement of the same subset.

## Problem

Callers who have a report as HTML must translate it into pdfgen calls by hand. The adapter turns a **documented subset** of HTML and CSS into the blocks pdfgen already lays out. It is not a browser: pdfgen has one flow (text blocks at x = 50, tables, images, SVG, fields, page breaks), one font per text block, no inline runs, and no horizontal layout. A text block as a whole can be coloured, aligned, underlined or struck through, letter-spaced and given a line height (decision 10). Anything the adapter cannot express fails with an error naming it and its line, never a silently wrong page. The existing engine, not a second one, does the layout.

Facts about the code that bound the design:

- A text block has one font and one size; there is no inline run, so bold or italic inside a paragraph cannot be drawn. Text is wrapped by `wrap`. A block carries one `TextStyle` (`Document::style_last`: alignment, colour, underline, strike-through, letter spacing, line height), which styles the whole block, a linked block included. Header and footer bands, tables and form fields are not styled.
- Tables are a grid of fixed widths and one font size, cells are plain text, no spans.
- Blocks stack; spacing is the 0.4 em paragraph gap built into `Layout::text` and an 8 pt gap after images and SVG.
- Fonts are the built-in faces (four when this was written, twelve now: Helvetica, Courier and Times, each regular, bold and slanted) or fonts added with `add_font`; a `FontId` has no name.
- Links, anchors and bookmarks attach to blocks (`link_last`, `add_anchor`, `add_bookmark`); roles (`heading_last`, `alt_last`) exist once PDF/UA lands; fields are blocks once forms land.
- `core/src/svg/xml.rs` is a strict SVG-oriented XML parser; HTML needs its own tokenizer (void elements, entities, `<style>` raw text).

## Goals

1. `Document::add_html(html, options)` appends the blocks for an HTML fragment or page to the document, in order.
2. A small, documented, testable subset: headings, paragraphs, line breaks, rules, lists, tables, images from `data:` URIs, inline SVG, links, form controls, page breaks, and the CSS properties that map onto what pdfgen can draw.
3. Rejection by name for everything else (an element, an attribute, a CSS property, a value), with the line number.
4. Existing features compose: ids become anchors, `a href="#id"` links to them, headings become roles and (optionally) bookmarks, `img alt` becomes alt text, `th`/`td` become the table, `input`/`select` become fields, `lang` and `title` fill the metadata when the document has none.
5. No network or file access, ever: nothing in the input can make the library read anything outside the string it was given.
6. The same control exists in the Rust core, the C ABI and all five wrappers.

## Non-goals

- A general CSS engine: no cascade beyond type, class and id selectors and inline `style`, no combinators, pseudo-classes, media queries, `@` rules (except `@page` size is rejected), `!important`, floats, positioning, flex or grid, columns, backgrounds, borders (except table cell borders, which the table already draws), `overflow`, units other than `px`, `pt`, `pc`, `mm`, `cm`, `in` (no `%`, `em`, `rem`, `vw`, except `em` in `letter-spacing` and `line-height` and `%` in `line-height`, both of the element's own font size). Text `color`, `text-align`, `text-decoration`, `letter-spacing` and `line-height` are accepted (section 3).
- Mixed inline formatting inside a block (`<b>` in the middle of a paragraph). A block is one font; `<b>`, `<strong>`, `<i>`, `<em>`, `<cite>`, `<var>`, `<dfn>`, `<u>`, `<ins>`, `<s>`, `<strike>`, `<del>`, `<span>` and `<a>` are accepted only when they wrap the **whole** content of their parent block (a paragraph that is entirely bold), and rejected with a clear message otherwise. This is the one constraint that makes real-world HTML fail often, and the message says to split the paragraph. Inline runs are a core layout feature, not an adapter feature, and out of scope.
- Scripts, `iframe`, `object`, `embed`, `video`, `audio`, `canvas`, external stylesheets (`link rel=stylesheet`), `@import`, `url()` of any kind other than a `data:` image in `img src`, `meta` (except `charset`), `base`, forms with `action`, `form` itself.
- Table `colspan`/`rowspan`, nested tables, captions, `thead`/`tfoot` ordering tricks (`thead` rows are the header; `tbody` and bare `tr` are the body).
- Right-to-left text, shaping, hyphenation, float/column flow.
- Images other than `data:image/jpeg;base64,...` and `data:image/png;base64,...` (the compressed formats pdfgen embeds) and inline `<svg>`; `data:image/svg+xml` is accepted (its text is passed to the SVG parser). GIF and other types are rejected by name (`img` needs JPEG, PNG or SVG).
- HTML5 error recovery. See section 1.

## Design

### 1. The accepted HTML

A strict tokenizer, not the HTML5 parsing algorithm:

- Well-formed enough: every non-void element has an explicit end tag (`p`, `li`, `td`, `tr` included), elements nest properly, attribute values are quoted, attribute names are case-insensitive and lowercased, element names lowercased. Void elements: `br`, `hr`, `img`, `input`, `meta`. A self-closing `/>` is accepted on void elements and on `svg` children.
- Entities: the five XML entities, `&nbsp; &copy; &reg; &mdash; &ndash; &hellip; &lsquo; &rsquo; &ldquo; &rdquo; &bull; &euro; &trade;` and numeric references; others are errors.
- `<!DOCTYPE html>` is allowed (nothing else), comments skipped, `<style>` content is raw text up to `</style>`, `<script>` and `<template>` are rejected, `<svg>...</svg>` is cut out as a balanced fragment (counting nested `<svg`) and handed to the SVG parser, with its line offset.
- Nesting depth 64, elements 200 000, input 16 MiB, class lists 64 names; errors name the line.
- Whitespace is collapsed as CSS `white-space: normal` does; `<pre>` is accepted and keeps lines and spaces, drawn in Courier if no `font-family` says otherwise.
- `<html>`, `<head>`, `<body>` are optional; `<title>` and `<html lang>` feed the document metadata (title, language) **only if the document has none yet**.

### 2. Elements and what they become

| HTML | pdfgen |
|---|---|
| `h1`..`h6` | a text block, bold, sizes 24, 20, 16, 14, 12, 11 pt by default (overridable by CSS), `heading_last(n)` (a role, used when PDF/UA is on), a bookmark of level n if `bookmarks` is set (levels fixed up: a skipped level is raised to the previous level + 1) |
| `p`, `div` (with only text), `li` content, `td` content, `pre`, `blockquote` | a text block of the paragraph's text; `br` is a line break (a newline in the text, which `wrap` honours); `div` containing blocks is a transparent container |
| `ul`, `ol` | one text block per `li`, prefixed `- ` or `1. ` (a font that lacks `•` would print `?`; the prefix is ASCII); nested lists indent by four no-break spaces (U+00A0) per level (decision 54 of `decisions.md`); the list is one structure when PDF/UA gets a list type later |
| `b`, `strong`, `i`, `em`, `cite`, `var`, `dfn`, `u`, `ins`, `s`, `strike`, `del`, `span`, `center` | no block of their own: they set the style of the block they wrap entirely (`b`, `strong` bold; `i`, `em`, `cite`, `var`, `dfn` italic; `u`, `ins` underline; `s`, `strike`, `del` line-through; `center` `text-align: center`), by the built-in rules below; `display: block` makes one a container. Anywhere else in running text they are rejected |
| `align` attribute | on `p`, `div` and `h1` to `h6`: `left`, `center`, `right` or `justify`, as `text-align` |
| `hr` | an `<svg>` line of the text width, drawn by the SVG layer (a 0.5 pt rule) |
| `table`, `thead`, `tbody`, `tr`, `th`, `td` | one `Table` (a `FontTable` when a font is selected): column widths from `width` attributes or CSS, else equal division of the text width; header from `thead` or a first row of `th`; cell text only (a cell with markup other than `br` is an error) |
| `img` | `Image::jpeg` or `Image::png` of the decoded `data:` URI, width from `width`/CSS (else the natural width capped at the text width), `alt` becomes alt text (`alt_last`), `alt=""` makes it decorative (`artifact_last`) |
| `svg` | `Svg::parse` of the fragment, width from `width`/CSS |
| `a href` | on a block whose whole content is the link: `link_last` (`http`, `https`, `mailto`, or `#id` to an anchor); an `a` inside running text is rejected with the same message as bold |
| any element with `id` | `add_anchor(id)` before its first block (ids are `A-Z a-z 0-9 . _ -`, unique) |
| `input type=text`, `textarea`, `input type=checkbox`, `input type=radio`, `select`/`option` | `add_field` with `name`, `value`, `checked`, `required`, `readonly`, `title` as tooltip, `width`/`height` from CSS or sensible defaults (200 x 20 pt; textarea 200 x 80 pt, multiline; box 14 pt); `<label for>` text becomes the tooltip if none |
| `<div style="page-break-before: always">` or `break-before: page`, and `page-break-after` | `add_page_break` before and after |
| `head`, `title`, `meta charset` | metadata as above |

### 3. CSS

Sources: `<style>` (type, class, id selectors and comma lists only; rules apply by specificity then order), and the `style` attribute. A property outside the table is rejected by name (not ignored), so `float: left` and `margin` fail instead of being dropped.

| Property | Applies to | Meaning |
|---|---|---|
| `font-size` | blocks | size in `px`, `pt`, `pc`, `mm`, `cm`, `in` (1 px = 0.75 pt); text 1 to 618 pt |
| `font-weight` | blocks | `bold` or 600 to 900 selects the bold face of the family; `normal` or 100 to 500 the regular |
| `font-style` | blocks | `italic` or `oblique` selects the slanted face of the family (Oblique for Helvetica and Courier, Italic for Times); `normal` the upright one. A table ignores it, and a face added with `name_font` has no italic. `<i>`, `<em>`, `<cite>`, `<var>` and `<dfn>` set it on their block |
| `text-align` | text blocks | `left`, `center`, `right`, `justify`, `start`, `end`; inherited |
| `color` | text blocks | a name, `#rgb`, `#rrggbb` or `rgb(r, g, b)`: the colour of the text and of its decoration; inherited |
| `text-decoration`, `text-decoration-line` | text blocks | `none`, `underline`, `line-through`, or both; added to the parent's (a decoration is drawn across its descendants and cannot be switched off inside them) |
| `letter-spacing` | text blocks | `normal` or a length (negative allowed) in `px`, `pt`, `pc`, `mm`, `cm`, `in` or `em`; clamped to -2 to 50 pt, not refused; inherited |
| `line-height` | text blocks | `normal`, a number, or a length in the units above or `%`; clamped to 0.8 to 3 times the font size, and to what the text area holds, not refused; inherited |
| `font-family` | blocks | a list; the first name known to the document wins: `Helvetica`/`Arial`/`sans-serif`, `Courier`/`Courier New`/`monospace` and `Times`/`Times New Roman`/`Georgia`/`serif` map to the built-in faces, any name registered with `Document::name_font` maps to that added font (bold and regular are two registrations, `Name` and `Name Bold`); an unknown first name falls to the next, and a list with no known name is an error |
| `width`, `height` | `img`, `svg`, `table`, form controls, `td`/`th` (width) | the length given |
| `page-break-before`, `page-break-after`, `break-before`, `break-after` | any block | `always`, `page` (page break), `auto`, `avoid` (accepted, ignored) |
| `display` | any | `none` (skipped with its subtree), `block`, `inline` (accepted on elements that are inline by default), others rejected |
| `margin-top`, `margin-bottom`, `margin` | blocks | rejected: the paragraph gap is fixed (a blank-line spacer is not a thing in the flow) |

Inheritance: `font-size`, `font-weight`, `font-style`, `font-family`, `text-align`, `color`, `letter-spacing` and `line-height` inherit; the rest do not (`text-decoration` is added to the parent's). A table is set in Helvetica or one added font at one size and takes none of the text-style properties, and neither does a form field. The built-in rules are the heading sizes and bold, `pre` in monospace, and the inline elements of section 2 (`b`, `strong`, `i`, `em`, `cite`, `var`, `dfn`, `u`, `ins`, `s`, `strike`, `del`, `center`); an author rule on the same element wins. An inline element sets its properties on its parent block when it wraps all of it.

### 4. API

```rust
pub struct HtmlOptions { pub bookmarks: bool }          // non_exhaustive, Default: false
impl Document {
    /// Gives an added font a name for CSS `font-family`. 1 to 64 bytes, no control or comma characters.
    pub fn name_font(&mut self, name: &str, font: FontId) -> Result<(), Error>;
    /// Parses `html` and appends its blocks. All-or-nothing: on error the document is unchanged.
    pub fn add_html(&mut self, html: &str, options: &HtmlOptions) -> Result<(), Error>;
}
```

One new error, `Error::BadHtml(String)` (message with line number and the element, attribute or property). `add_html` parses and converts completely into a list of blocks and side-list entries before touching the document, so a failure leaves it unchanged; the new blocks are validated by the same rules as hand-added ones when `render` runs. HTML parsing and CSS are `core/src/html/` modules (`tokenize.rs`, `css.rs`, `convert.rs`), std only, no `unsafe`.

### 5. C ABI

```c
#define PDFGEN_HTML_BOOKMARKS 1
int32_t pdfgen_doc_name_font(PdfgenDoc *doc, const char *name, int32_t font);
int32_t pdfgen_doc_add_html(PdfgenDoc *doc, const uint8_t *html, size_t len, int32_t flags);
```

`html` is UTF-8, not NUL-terminated, at most 16 MiB; NULL with `len` above 0 `PDFGEN_ERR_NULL`; invalid UTF-8 `PDFGEN_ERR_UTF8`; unknown flag bits, a built-in or unknown font code, or a bad name `PDFGEN_ERR_ARG`; an HTML the core rejects `PDFGEN_ERR_CORE` with the line and the feature in `pdfgen_last_error()`; the document is unchanged on every error. Wrappers: `NameFont(string, CustomFont)` and `AddHtml(string html, bool bookmarks = false)` in .NET, `nameFont`/`addHtml` in Node.js and Java, `name_font`/`add_html` in Python, `NameFont`/`AddHtml` in Go.

## Testing

- **Unchanged defaults:** a document that never calls `add_html` or `name_font` renders byte-identical to the previous release.
- **Equivalence:** for each element row, the HTML renders **byte for byte the same PDF** as the document built by the corresponding hand-written calls (the adapter's contract is "it is only a front end"). One test per table row and per CSS property.
- **Tokenizer:** well-formed pages; each error (unclosed element, mismatched tags, unquoted attribute, unknown entity, `<script>`, a second DOCTYPE, `<style>` with `@import`), each with its line number; void elements; `<style>` and `<svg>` raw regions; entity forms; depth 64 and 65; 16 MiB limit; 200 000 elements; truncation at every byte of a sample never panics; mutation fuzz of generated pages: no panic, no hang, successes render to valid PDFs.
- **CSS:** specificity and order; `style` beats rules; inheritance; each accepted property; each rejected property and value by name (`margin`, `float`, `%` and `em` outside the places above); a selector with a combinator rejected.
- **Fonts:** `font-family` fallbacks, `name_font` regular and bold pairs, unknown family, a duplicate name.
- **Inline formatting:** a fully bold paragraph accepted; bold in the middle, a link in running text and a nested `span` rejected with the message that says to split the paragraph.
- **Images and SVG:** a valid `data:` JPEG and PNG (with and without alpha), a bad base64, a bad PNG, a `data:image/gif`, an `http:` `src`, a `file:` `src` (rejected, no read happens: tested by a path to a file the test makes, which must not be opened); a PNG whose decoded size passes the content limit; inline SVG sized by CSS; an SVG error reports the HTML line.
- **Composition:** ids and in-page links resolve; headings with `bookmarks`; PDF/UA mode accepts a page with headings, alt text and a table and rejects an `img` without `alt`; a form page; a page with a PDF/A font set validates with veraPDF.
- **Atomicity:** an error in the last element leaves the document and its side lists unchanged.
- **Wrappers and ABI:** the HTML of the README's example in each wrapper renders and its text and links read back; errors carry the line.
- **Docs:** README section with the subset tables, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S1a | `html/tokenize.rs` and `html/css.rs` with their tests and fuzz | parser tests pass |
| S1b | `html/convert.rs`, `Document::add_html`, `name_font`, `Error::BadHtml`, equivalence tests, composition tests | core tests pass, defaults byte-identical |
| S2 | C ABI (two functions), header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README (subset tables), roadmap, decision log | Docs match behaviour |

Minor release: 0.12.0.

## Risks

- **Expectation gap.** People will hand it real-world HTML and hit the strictness (inline `<b>`, `margin`, `%`). The error says exactly what to change, and the README leads with the subset. This is the price of "never a silently wrong page".
- **Strict tokenization is not HTML5.** Pages relying on implied end tags (`<p>` without `</p>`, `<li>` without `</li>`) fail with a line number. Accepted; an HTML5-conformant parser is a large piece of code (and a dependency the policy does not allow).
- **Untrusted input** passes through three parsers (HTML, CSS, SVG) and `base64` for images; each is std-only, bounded, iterative and fuzzed, and `security-reviewer` must review the HTML and CSS modules.
- **A new `Error` variant** breaks exhaustive `match`, as before.

## Decisions

1. **A front end to the existing blocks, not a second layout engine.** Equivalence tests pin it.
2. **Strict, name-and-line rejection** for unsupported markup and CSS.
3. **Well-formed subset tokenizer, no HTML5 error recovery.**
4. **Whole-block inline formatting only.**
5. **Images only as `data:` JPEG, PNG (or SVG); no network or file access.**
6. **Fonts by name through `name_font`**, with built-in aliases.
7. **`add_html` is atomic** and appends; `bookmarks` is an option; metadata comes from the page only when the document has none.
8. **0.12.0, alone.**
9. **PNG in `img`, refused against the content limit before it is inflated.** A PNG decodes to many times its size in the page, so `add_html` refuses an `img` whose PNG would decode (pixels and mask) to more than `max_content_bytes` less the image data the document already holds, from its header, before inflating (such a document cannot render). Rejected: no check until `render`, which lets a 16 MiB page make the library hold gigabytes first; a check after the decode, which still allocates the image to refuse it; a fixed per-page cap, which ignores what the document already holds. A JPEG is held as it comes, so it is never refused here, but its bytes count against what a PNG after it can use.
10. **Text style is per block, through `Document::style_last`.** The note first rejected `color`, `text-align`, `line-height`, `letter-spacing` and `text-decoration` because no block could carry them. A `TextStyle` per text block (alignment, colour, underline, strike-through, letter spacing, line height) was added to the core, and the adapter maps those CSS properties and the `u`, `ins`, `s`, `strike`, `del`, `center` elements and the `align` attribute onto it; there is no inline run, so the whole block takes it. Out-of-range letter spacing and line height are clamped, not refused, because CSS authors write values the PDF cannot use and a clamped page is still right in kind. Tables and form fields take none of it. `style_last` is a Rust-core call only: no C ABI function or wrapper call sets it, so HTML is how a wrapper reaches it. Rejected: inline runs, which are a layout feature and out of scope (decision 4); a refusal of out-of-range values, which would fail pages for a size the user cannot see.
11. **The built-in faces grew from four to twelve,** so `font-style: italic | oblique` and `<i>`, `<em>`, `<cite>`, `<var>`, `<dfn>` pick the slanted face of the block's family (Oblique for Helvetica and Courier, Italic for Times), and `Times`, `Times New Roman`, `Georgia` and `serif` name the Times faces. A table is Helvetica or an added font, so it ignores the slant and refuses Courier and Times; a face added with `name_font` has no italic, so italic text in one stays upright.
