# Design note: page size and margins

Status: implemented after v0.7.2 (`core/src/lib.rs`, `core/src/forms.rs`, `core/src/html/convert.rs`, `ffi/src/lib.rs`).
Roadmap item: P0, "Text, tables, images and pagination" (the main gap there was a fixed A4 page with 50 pt margins).

## Problem

`PAGE_W`, `PAGE_H` and `MARGIN` were compile-time constants (595, 842, 50). A report for US Letter, a landscape
table or a bound document with a wide inner margin could not be produced.

## API

`PageSetup` holds `width`, `height`, `margin_top`, `margin_right`, `margin_bottom` and `margin_left`, in points.
`Document::set_page(PageSetup) -> Result<(), Error>` sets it and `Document::page()` reads it. The C ABI has one call,
`pdfgen_doc_set_page(doc, width, height, margin_top, margin_right, margin_bottom, margin_left)`, and each wrapper
one method with the same six numbers. There is no getter in the C ABI or the wrappers (as for metadata).

`PageSetup::default()` is the old page (A4, 50 pt on every side). A document that never calls `set_page`, or sets
the default, renders to the same bytes as before (`core/tests/page.rs`).

## Rules

| Rule | Value | Why |
|---|---|---|
| Page side | 72 to 14400 pt | 14400 pt (200 inches) is the largest page ISO 32000-2 Annex C asks every consumer to handle; below one inch nothing useful fits. |
| Margin | 0 or more, finite | A page with no margin is valid (full-bleed images). |
| Text area | at least 36 pt wide and tall | A column must be wider than its 8 pt cell padding and a line may be up to `height / 1.2` pt; 36 pt is a floor that keeps both usable and keeps the arithmetic far from zero. |

All failures are `Error::BadDimension`, which the C ABI maps to `PDFGEN_ERR_ARG`. No new error variant or code was
added. A rejected call leaves the old page.

## What follows the page

- The media box of every page (`/MediaBox [0 0 W H]`).
- The first line of a page (`height - margin_top`), the bottom limit of every block (`margin_bottom`), the left edge
  of every block (`margin_left`).
- The wrap width of text and the scale of images and SVGs (`width - margin_left - margin_right`).
- The ceiling of a text size (`render` rejects a size whose line is taller than the text area) and the row height
  that fails with `RowTooTall`.
- Header and footer slots: left at `margin_left`, right ending at `width - margin_right`, centre in the middle of the
  text area. Baselines stay 30 pt from the page edge (`BAND_OFFSET`).
- The table coordinate bound: the widths of a table must add up to at most `32767 - margin_left`.
- Form fields: a text field, drop-down, check box or radio button must also fit the text area (`BadField`
  otherwise); the old 495 x 700 and 100 pt caps still apply as upper bounds.
- The text size ceiling is the text height / 1.2 but never above `MAX_FONT_SIZE` (1000), so a large page keeps every
  coordinate inside the +-32767 bound.
- `add_html`: a table with no width, a rule and an image wider than the text get the text width of the page *at the
  time of the call*. Set the page first, as with fonts and limits.

## Decisions

1. **One struct, six values, validated together.** Margins depend on the sides (the text area), so a partial setter
   would need a rule for the order of calls.
2. **Per-side margins.** Gutters and letterheads need an unequal margin; a single margin value would have forced a
   second API later.
3. **The page applies to the whole document**, not per page or section. Mixed orientations are a later feature.
4. **The note icon stays on the page.** It is 20 pt wide and sits from 25 to 5 pt left of the text. With a left margin
   under 25 pt its box is moved to end at `max(margin_left - 5, 20)`, so it is on the page and covers the start of the
   text instead of leaving the media box.
5. **A header or footer is not moved by the margins.** A margin under 30 pt puts it inside the text area; the caller
   owns that. Moving it would change the documented baselines.
6. **An HTML rule is built for the text width** (its SVG is `text_w` x 1, drawn at scale 1), so it is 1 pt high with
   a 0.5 pt stroke on every page. An HTML font size larger than the text height / 1.2 fails in `add_html` with a line
   number, not later in `render`.
7. **The old constants stay** as the defaults of `PageSetup` (`PAGE_W`, `PAGE_H`, `MARGIN`).

## Tests

- `core/tests/page.rs`: validation and boundaries, media box, first line position, wrapping to the text width,
  pagination between margins, image scaling in both dimensions, `RowTooTall`, the text size ceiling, headers and
  footers, the note icon, `add_html`, and the unchanged default output.
- `ffi/tests/ffi.rs`: `page_size_and_margins_through_the_c_abi`.
- One test file in each wrapper.
