# Design note: fonts, Unicode and embedding

Status: draft for review. Not implemented. Written against v0.2.2 (`core/src/lib.rs`, `ffi/src/lib.rs`).
Roadmap item: P0, "Fonts, Unicode and font embedding" (see `ROADMAP.md`).

## Problem

pdfgen writes text with four built-in faces (Helvetica, Helvetica-Bold, Courier, Courier-Bold) in WinAnsi encoding.

- Any character outside ASCII and Latin-1 is written as `?` (`winansi_code`).
- Nothing is embedded; the viewer supplies the font.
- A caller cannot choose another typeface or write most non-Western-European languages.

PDF/A, PDF/UA and the HTML/CSS adapter on the roadmap all need embedded fonts and a Unicode text mapping, so this is the first dependency to remove.

## Goals

1. A caller supplies a TrueType font file and uses it for text, including any Unicode character the font has a glyph for.
2. Only the glyphs actually used are embedded (a subset), so output size stays reasonable.
3. Text copied or searched in a viewer yields the original Unicode (ToUnicode map).
4. Documents that use only the four built-in faces produce the same PDF bytes as v0.2.2.
5. The font parser, which reads untrusted bytes, cannot panic, hang or allocate without bound, and the font bytes count against the existing size limits.

## Non-goals (this design)

- Text shaping: no ligatures, kerning (`kern`/`GPOS`), bidirectional text, or complex scripts (Arabic, Indic, Thai). Latin, Cyrillic, Greek and CJK with a suitable font work; scripts that need shaping will render incorrectly.
- OpenType/CFF (`.otf` with CFF outlines), TrueType collections (`.ttc`), variable fonts, WOFF/WOFF2, colour fonts, Type 3.
- Font fallback, synthetic bold/italic, system font discovery, vertical writing.
- Bundling a font with the library. Callers bring their own font file.
- PDF/A conformance itself. This design provides the embedding it requires.

## Current state (what the change touches)

| Area | Today | Consequence |
|---|---|---|
| `Font` | `Copy` enum with four variants; `Block::Text { font: Font, .. }` | A custom font cannot be a variant. It needs a document-scoped handle. |
| Object ids | Fixed in `Layout::finish`: 1 catalog, 2 pages, 3..=6 fonts, 7..=10 descriptors, images from 11 | Custom fonts need ids allocated after these, without moving them. |
| Measuring | `Font::text_width` and `wrap` sum a per-char WinAnsi width table | Must also work from a font's `cmap` and `hmtx` data. |
| Writing | `put_text` writes a literal string `( ... ) Tj` of WinAnsi bytes | Custom fonts need two-byte glyph ids as a hex string `< ... > Tj`. |
| Tables | `Table` has `font_size` and no field to choose a face | Custom fonts in tables are a separate step (slice 3). |
| ABI | `pdfgen_doc_add_text(..., int32_t font, ...)`; codes 0..3, anything else is `PDFGEN_ERR_ARG` | Custom fonts need a new export and a code range that cannot collide with 0..3. |
| Limits | `MAX_CONTENT_BYTES` = 256 MiB for page content plus image data | Font bytes must count against it too. |
| Core dependencies | `miniz_oxide` only; `deny.toml` allows MIT, Apache-2.0, BSD-2/3, ISC, Unicode-3.0, Zlib | A new crate must pass `cargo deny check`. |

## Design

### 1. Public Rust API

Keep `Font` unchanged. Add a document-scoped handle and a reference type that accepts either.

```rust
pub struct FontId(u32);                       // handle into one Document's font list

pub enum FontRef { Standard(Font), Custom(FontId) }
impl From<Font> for FontRef { .. }
impl From<FontId> for FontRef { .. }

impl Document {
    /// Parses and validates `ttf`, stores it, returns a handle.
    pub fn add_font(&mut self, ttf: Vec<u8>) -> Result<FontId, Error>;
    pub fn add_text(&mut self, text: &str, font: impl Into<FontRef>, size: f32) -> &mut Self;
}
```

Existing calls such as `doc.add_text("x", Font::Helvetica, 11.0)` still compile. `Block::Text` holds a `FontRef`. A `FontId` is only valid for the `Document` that created it. Using it with another document fails at `render` with an error (the id is out of range), never a panic or out-of-bounds access.

### 2. Font file handling

Accepted: single TrueType fonts with `glyf` outlines. Rejected with a new `Error::BadFont(String)`: CFF, `.ttc`, WOFF, variable fonts (`fvar`), files missing a required table, or with offsets or counts outside the file.

Required tables: `head`, `hhea`, `hmtx`, `maxp`, `cmap`, `loca`, `glyf`. Used if present: `OS/2`, `post`, `name`.

- **Character map:** `cmap` format 4 (BMP) and format 12 (full Unicode).
- **Advance widths:** `hmtx`, scaled by `unitsPerEm`, giving the same 1/1000 em units the code uses today.
- **Embedding permission:** if `OS/2.fsType` has the "restricted license" bit (0x0002) set, reject the font. Other embedding bits are accepted; the caller is responsible for the license of the font they supply.

### 3. PDF structure

Per used custom font, emit a composite font:

- `Type0` font, `Encoding /Identity-H`, one descendant `CIDFontType2` with `CIDToGIDMap /Identity`.
- `W` array with advances for the glyph ids used.
- `FontDescriptor` with `FontFile2` (the subset, Flate-compressed with the existing `deflate`), flags, bbox, ascent, descent, cap height from `head`, `hhea`, `OS/2`.
- `ToUnicode` CMap mapping each used glyph id back to its code point(s).
- `BaseFont` of the form `ABCDEF+Name`. The six-letter tag is derived deterministically from the font bytes and used glyph set (a simple non-cryptographic hash), not random, so output is reproducible.

Only fonts that are used in a `Block::Text` are emitted. The four standard fonts keep their current fixed ids and are always emitted, which is how goal 4 holds.

### 4. Subsetting

Keep original glyph ids (zero the outline data of unused glyphs and keep `loca` size unchanged) instead of renumbering. This lets `CIDToGIDMap /Identity` and the content stream use the font's real glyph ids with no remapping table. Always keep glyph 0 (`.notdef`). For composite glyphs, keep every component glyph, transitively, with a recursion depth limit. Drop tables not needed for rendering (`name` may stay for the descriptor).

Tradeoff: the subset is larger than a renumbered one because `loca` and `hmtx` keep one entry per original glyph. The glyph outlines are the bulk of a font, so this is acceptable. Renumbering can be added later without an API change.

### 5. Measuring and wrapping

Introduce a small internal measure abstraction so `wrap` and `Layout::text` work for both kinds of font:

- Standard fonts: unchanged behaviour (WinAnsi code, then table width).
- Custom fonts: code point, then glyph id via `cmap`, then advance via `hmtx`. A code point with no glyph maps to glyph 0.

`wrap` stays linear in the input length. Glyph lookups are binary searches over the cmap segments, so the cost per character is O(log n) in the cmap size, not O(n).

### 6. Missing glyphs

Today a missing character becomes `?`. For custom fonts, a code point with no glyph is written as glyph 0 (`.notdef`, usually a box), which makes the gap visible. This is an open question below (an opt-in strict mode that errors instead).

### 7. Parser choice and security

The parser reads untrusted bytes, the same class of risk as the JPEG parser. Two options:

| Option | For | Against |
|---|---|---|
| Existing crates, pinned exactly: `ttf-parser` for parsing and `subsetter` for subsetting | Less code to own; built to avoid panics and unsafe | New transitive code in the core build; licenses and advisories must be checked with `cargo deny check`; crate names, versions and licenses here are **[INFERENCE]** and unverified |
| Hand-written minimal parser and subsetter in `core/` | No new dependency; only the tables we use | More code and a larger attack surface to review, fuzz and maintain |

Recommendation: use the crates if `cargo deny check` passes and they have no open advisories; otherwise write the minimal parser. The wrappers' "no third-party runtime dependencies" rule is unaffected, since the dependency would sit in the Rust core like `miniz_oxide`. Decide this before writing code.

Requirements either way:

- No `unsafe`. Every offset, length and count is bounds-checked before use. Never allocate based on a count read from the file without checking it against the remaining bytes.
- Caps: font file at most 16 MiB (**proposed**), at most 64 fonts per document (**proposed**), glyph count bounded by `maxp`, composite-glyph recursion depth bounded.
- The font file bytes and the embedded subset count against `MAX_CONTENT_BYTES`.
- Panics must not cross the C boundary. The existing `catch_unwind` in every export already covers this; the new export follows the same rule.
- Review by the `security-reviewer` agent before release, and a mutation test (below).

### 8. C ABI and wrappers

One new export: `pdfgen_doc_add_font(PdfgenDoc*, const uint8_t* data, size_t len, int32_t* out_font) -> int32_t`. The returned code is usable as the `font` argument of `pdfgen_doc_add_text`. Built-in codes stay 0..3; custom fonts return codes from 4 upward, so existing callers are unaffected and a bad code still gives `PDFGEN_ERR_ARG`.

This is a 7-site change per `AGENTS.md`: `ffi/src/lib.rs`, `ffi/include/pdfgen.h`, `dotnet/PdfGen/Native.cs`, `node/src/native.js`, `python/pdfgen/_native.py`, the Java `Native.java`, and the cgo comment in `go/pdfgen.go`. Run `tools/abi-check.py` afterwards. Each wrapper also needs a public type for a loaded font. Which error code `BadFont` maps to (a new code or an existing one) is an open question.

Versioning: additive, so 0.3.0.

## Testing

- **Unchanged output:** documents using only built-in fonts render byte-identical to v0.2.2 (goal 4). Pin this with a golden comparison.
- **Unit:** parse a fixture font; check `cmap` lookups, advances, subset contents (every used glyph and every composite component present), deterministic subset tag.
- **Validity:** output passes `qpdf --check` and the existing Arlington and content-stream checks (`external_pdfs`). Reuses the existing CI path.
- **Round trip:** extract text from a rendered PDF (the dev-dependency `lopdf` can read it) and compare with the input, to prove the ToUnicode map.
- **Hostile input:** mutate and truncate a valid font many times; `add_font` and `render` must return `Err` or `Ok`, never panic or hang. The repo already has slow fuzz-style tests (see the comment in `Cargo.toml`), so follow that pattern.
- **Fixture font:** needs a license compatible with the repo. Prefer a small subset of an SIL OFL font committed with its license text and a `SOURCE.txt`, like `core/tests/arlington/`. Do not use a font with unclear terms.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S1 | Core only: `add_font`, parse, measure, subset, embed, ToUnicode, `BadFont`, caps, tests | Rust tests pass; qpdf and Arlington accept the output; built-in-font output unchanged |
| S2 | FFI export and all five wrappers in one change | `abi-check.py` and `version-check.py` pass; each wrapper's tests render a document with a custom font |
| S3 | Custom fonts in tables | Table cells and header use a chosen font; same wrapping and `RowTooTall` rules |
| S4 | Optional: renumbering subsets, strict missing-glyph mode | Smaller output; opt-in error on a missing glyph |

Documentation (`README.md` Fonts section, `ROADMAP.md` status) updates with S1 and S2.

## Risks

- **Parser bugs on hostile input.** Mitigation: section 7 requirements, mutation test, security review.
- **Scope creep into shaping.** Without kerning and shaping, text looks plainer than a browser's. State this in the README so it is not mistaken for a bug.
- **Output size.** Keeping original glyph ids leaves per-glyph table entries for every glyph in the font. Measure on a large CJK font before committing to this approach.
- **Wrapper surface.** Five wrappers each add a type; keep the shape identical to avoid drift.

## Open questions

1. Crates (`ttf-parser`, `subsetter`) or a hand-written parser? Needs a `cargo deny check` and advisory review.
2. Missing glyph: `.notdef` by default (proposed), or an error by default?
3. Are the proposed caps (16 MiB per font, 64 fonts) right?
4. Which fixture font, and is it acceptable to commit an OFL font with its own license file?
5. Should `BadFont` get a new C error code or reuse an existing one?
6. Do tables get a font choice in 0.3.0 (S3) or later?
