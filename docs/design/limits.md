# Design note: configurable limits

Status: draft for review. Not implemented. Written against v0.3.0 (`core/src/lib.rs`, `core/src/truetype.rs`, `ffi/src/lib.rs`).
Roadmap item: P0, "Memory and resource limits" (see `ROADMAP.md`).

## Problem

pdfgen refuses input that would make it do unbounded work, but every bound is a compile-time constant:

| Limit | Value | Enforced in | When |
|---|---|---|---|
| Pages | 10 000 (`MAX_PAGES`) | `Layout::new_page` | `render` |
| Content bytes | 256 MiB (`MAX_CONTENT_BYTES`) | `Layout::check_size`, `finish` | `render` |
| Table columns | 256 (`MAX_COLUMNS`) | `check_table_dims` | start of `render` |
| Fonts per document | 64 (`MAX_FONTS`) | `Document::add_font` | `add_font` |
| Font file size | 16 MiB (`MAX_FONT_BYTES`) | `truetype::parse` (and the FFI, before its copy) | `add_font` |
| JPEG pixels | 100 Mpx (`MAX_JPEG_PIXELS`) | `parse_jpeg` | `Image::jpeg`, before any document exists |

"Content bytes" means uncompressed page content, image data, the font files text used, and the embedded subsets (`render`, decision 7 and 22 in `docs/design/decisions.md`).

A service that renders documents from untrusted input cannot set a budget below these numbers. 256 MiB of content can mean several times that in memory during `render` (the page buffers, the deflate output, and the file being assembled), so a host with 64 requests in flight needs a smaller cap per request. Today the only way to get one is to validate input before calling pdfgen.

The roadmap also lists a known flaw in the same area: the content cap can be overshot by about one line.

## Goals

1. A caller can set a lower value for each resource limit, per document.
2. A document that sets nothing behaves exactly as in v0.3.0 (same limits, byte-identical output; `core/tests/builtin_golden.rs` still holds).
3. The cap holds: for text, the content total never passes `max_content_bytes` (today it can by about one line).
4. The same control exists in the Rust core, the C ABI and all five wrappers.
5. Tests for a limit run in milliseconds, not by building 256 MiB.

## Non-goals

- Raising a limit above today's value (see "Ceilings" for why).
- Geometry rules: text and table font sizes, column widths, the 32767 coordinate bound, page size and margins. These keep the PDF's coordinates valid; they are not resource budgets.
- Time or CPU limits, a limit on the size of the output file after deflate, a limit on process memory.
- A JPEG pixel limit (see open question 5).
- Limits on rows, cells or text length. They are already bounded by the content and page caps.

## Design

### 1. Which limits are exposed

Five, the ones enforced inside a `Document`:

| Name | Default and ceiling | Floor |
|---|---|---|
| `max_pages` | 10 000 | 1 |
| `max_content_bytes` | 256 MiB | 1 |
| `max_columns` | 256 | 1 |
| `max_fonts` | 64 | 0 |
| `max_font_file_bytes` | 16 MiB | 1 |

The floors are the smallest value that is not self-contradictory: a document always has one page, so 0 pages could never render; 0 fonts is allowed because it means "no added fonts".

### 2. Ceilings: lower only

A caller may lower a limit, never raise it. The defaults are the ceilings.

Reason: `core/src/lib.rs` asserts `MAX_CONTENT_BYTES * 2 < 10^10`, because the xref table writes every offset in 10 digits, so a file must stay under 10^10 bytes. The 2x is the margin for deflate overhead and per-object bytes. Raising the content cap would break that bound. The page cap has the same shape: 10 000 pages is also what `wrap` uses to bound its line allocation. Keeping the ceilings fixed keeps every existing safety argument true.

### 3. Rust API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    pub max_pages: usize,
    pub max_content_bytes: usize,
    pub max_columns: usize,
    pub max_fonts: usize,
    pub max_font_file_bytes: usize,
}

impl Limits {
    /// The defaults, which are also the highest values `Document::set_limits` accepts.
    pub const CEILING: Limits = ..;
}
impl Default for Limits { /* Limits::CEILING */ }

impl Document {
    pub fn limits(&self) -> Limits;
    /// Fails with `Error::BadLimit` if a field is below its floor or above its ceiling, or if the fonts already
    /// added do not fit the new font limits. On failure the old limits stay.
    pub fn set_limits(&mut self, limits: Limits) -> Result<(), Error>;
}
```

- `#[non_exhaustive]` lets a later release add a limit without breaking callers; they build one with `let mut l = Limits::default(); l.max_pages = 100;`.
- A clone of a document keeps its limits.
- New `Error::BadLimit(String)` (open question 1).

### 4. Where each limit applies

- `max_pages`, `max_content_bytes`: `Layout` holds a copy. `new_page` and `check_size` read it instead of the constants. `Layout::text` already bounds wrapping by `MAX_PAGES`; it uses `max_pages`, so a low page cap also stops `wrap` allocating early.
- `max_columns`: `check_table_dims` takes the limit.
- `max_fonts`, `max_font_file_bytes`: `add_font` reads them. `max_content_bytes` also replaces `MAX_CONTENT_BYTES` in the "font files together" check. `set_limits` re-checks the fonts the document already holds (count, and each file's size) and fails if they exceed the new values.
- Limits are checked where they were checked before: font limits at `add_font`, the others at `render`. A caller should call `set_limits` before adding fonts.
- `truetype::subset` and `Glyphs::new` re-validate with the ceiling, not the document's limit; the font was already accepted.

### 5. Tightening the content cap

`check_size` runs after a line or an image is written, so the buffer can pass the cap by one write. A text line can be large: the zero-advance clamp (decision 25) allows up to about 495 000 glyphs per line at size 1, or about 2 MB of hex. With a cap of 1 MiB that overshoot would be bigger than the cap.

Change: check before writing. `put_text` and `put_custom` know the bytes they are about to append; they (or their caller) call a `check_size_with(extra)` first, so the total never passes the cap for text. An image is counted into `image_bytes` before it is placed, and that is already checked, so it keeps its place. The deflated output is not part of the budget, as today.

This also removes the "overshot by about one line" caveat from the README and roadmap.

### 6. C ABI

Two functions and five constants, so a later limit is one new constant and no new function:

```c
#define PDFGEN_LIMIT_PAGES          0
#define PDFGEN_LIMIT_CONTENT_BYTES  1
#define PDFGEN_LIMIT_COLUMNS        2
#define PDFGEN_LIMIT_FONTS          3
#define PDFGEN_LIMIT_FONT_FILE_BYTES 4

int32_t pdfgen_doc_set_limit(PdfgenDoc *doc, int32_t limit, size_t value);
int32_t pdfgen_doc_get_limit(const PdfgenDoc *doc, int32_t limit, size_t *out_value);
```

- An unknown `limit` is `PDFGEN_ERR_ARG`. A value outside floor and ceiling is rejected with the message from core (open question 4 on the code).
- `size_t` matches the existing `len` arguments. Every ceiling fits in 32 bits.
- Alternative considered: a `PdfgenLimits` struct passed by pointer. It needs a struct layout in five FFI mechanisms (koffi, ctypes, FFM, P/Invoke, cgo) and a size field for compatibility. Not worth it for five integers (open question 3).

The constants are compared by `tools/abi-check.py` against every wrapper, as the existing ones are. That is 7 sites for the two functions and the constants.

### 7. Wrappers

One setter and one getter per wrapper, plus a `Limit` enum mirroring the constants, so each wrapper adds about four members and later limits add only an enum value:

| Wrapper | Shape (names to follow each wrapper's conventions) |
|---|---|
| .NET | `enum PdfLimit`; `doc.SetLimit(PdfLimit, long)`, `doc.GetLimit(PdfLimit)` |
| Node.js | `Limit` object; `doc.setLimit(Limit.Pages, n)`, `doc.getLimit(Limit.Pages)` |
| Python | `Limit` `IntEnum`; `doc.set_limit(Limit.PAGES, n)`, `doc.limit(Limit.PAGES)` |
| Java | `enum Limit`; `doc.setLimit(Limit, long)`, `doc.getLimit(Limit)` |
| Go | `type Limit int`; `doc.SetLimit(Limit, uint64) error`, `doc.Limit(Limit) (uint64, error)` |

A value that does not fit the language's integer type (negative, or above `size_t`) is rejected in the wrapper with its normal argument error, before any native call.

## Testing

- **Unchanged defaults:** `core/tests/builtin_golden.rs` and the whole existing suite pass untouched.
- **Each limit, at the edge:** `n` accepted, `n + 1` rejected, with small caps (for example 3 pages, 64 KiB, 2 columns, 1 font, a 2 KiB font file). These run in milliseconds and replace nothing; the 256 MiB tests stay as they are.
- **The cap holds:** a document of long text lines under a small `max_content_bytes` fails with `TooLarge` and the content buffer never passes the cap. This test fails on v0.3.0.
- **`set_limits` validation:** each field below its floor, above its ceiling, and the fonts-already-added cases; the old limits stay after a failure; a clone keeps its limits.
- **Interactions:** a low `max_pages` stops `wrap` early; `max_content_bytes` also bounds the font files together.
- **C ABI:** set and get round-trip, unknown limit id, out-of-range value, NULL doc, NULL out pointer.
- **Wrappers:** set, read back, and see the limit enforced at `render`; a bad value is rejected in the wrapper.
- **Docs:** the README limits table and the roadmap row.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S1 | Core: `Limits`, `set_limits`, `limits`, `Error::BadLimit`, the five enforcement points, check-before-write for text, tests | Core tests pass, defaults byte-identical, the cap test above passes |
| S2 | C ABI, header, `abi-check.py`, five wrappers, wrapper tests | `abi-check.py` and every wrapper suite pass |
| S3 | README limits table, roadmap, decision log | Docs match behaviour |

S1 and S2 land together (`AGENTS.md`: public core API changes need every wrapper updated in the same change). It is additive but adds a public `Error` variant, so it is a minor release: 0.4.0. It batches well with metadata (roadmap, P1), because both need the same seven-site ABI work.

## Risks

- **Surprise failures.** A caller that sets a low cap gets `TooLarge` or `BadLimit` from calls that worked before. The default is unchanged, so only callers who opt in see it.
- **Order dependence.** Font limits apply at `add_font`, the others at `render`. The note, the header and the wrapper docs must say to set limits first; `set_limits` re-checks existing fonts so the failure is not silent.
- **A new `Error` variant** breaks exhaustive `match` on `Error`, as `BadFont` did in 0.3.0.
- **`size_t` width.** On a 32-bit build every ceiling still fits; the wrapper checks reject anything larger.

## Open questions

1. New `Error::BadLimit`, or reuse `BadDimension`? A new variant is accurate and breaks exhaustive matches once more; reusing it labels a limit mistake as a geometry mistake.
2. Is "lower only" right? Raising needs a new bound that keeps the 10^10-byte xref argument true.
3. Two functions with a limit id (proposed), or one function taking a struct?
4. A value out of range through the C ABI: `PDFGEN_ERR_ARG` (the header defines it as "an argument is out of range") or `PDFGEN_ERR_CORE` (every other core rejection)?
5. Include a JPEG pixel limit? `Image::jpeg` runs before a document exists, so it would need its own entry point such as `Image::jpeg_with_max_pixels`.
6. Ship in 0.4.0 together with metadata, or alone?
