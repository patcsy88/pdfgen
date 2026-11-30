# pdfgen

Small PDF report generator in Rust with a C ABI and wrappers for .NET, Node.js, Python, Java and Go. It lays out
wrapped text, tables (repeating header row across pages), RGB/gray/JPEG images
and explicit page breaks, and writes a PDF 2.0 (ISO 32000-2) file.

Licensed `MIT OR Apache-2.0` (see `LICENSE-MIT` and `LICENSE-APACHE`). The vendored
Adobe font metrics in `core/afm/` have their own terms; see [Licenses](#licenses).

| Path | What |
|---|---|
| `core/` | `pdfgen-core` crate: document model, layout, PDF writer |
| `ffi/` | `ffi` package, built as `libpdfgen_ffi.so` (`.dylib`, `.dll`): C ABI over the core |
| `dotnet/PdfGen/` | .NET 10 P/Invoke wrapper |
| `dotnet/PdfGen.Tests/` | xunit tests that call the native library through the wrapper |
| `node/` | Node.js wrapper (koffi) and its tests |
| `python/` | Python wrapper (`ctypes`) and its tests |
| `java/` | Java 25 wrapper (foreign function API) and its tests |
| `go/` | Go wrapper (cgo) and its tests |
| `core/afm/` | Adobe AFM font metrics used for text widths, plus their license |
| `tools/gen_fontdata.py` | regenerates `core/src/fontdata.rs` from `core/afm/` |
| `deny.toml` | license allowlist, advisory, ban and source policy for `cargo deny` |

## Key features

- **Layout:** wrapped text, tables whose header row repeats across pages, RGB, gray and JPEG images, and
  explicit page breaks, on A4 pages with 50 pt margins. The output is PDF 2.0 and byte-identical for
  identical input.
- **Fonts:** Helvetica, Helvetica-Bold, Courier and Courier-Bold in WinAnsi (ASCII and Latin-1; any other
  character is written as `?`; nothing is embedded; widths come from Adobe's AFM files), or a TrueType font
  you add: subset to the glyphs used, embedded, any Unicode character the font has is written and copyable.
  No text shaping (no kerning, ligatures, bidirectional text or complex scripts).
- **One C ABI, five wrappers:** .NET, Node.js, Python, Java and Go call the same `libpdfgen_ffi`. Python and
  Go use only their standard library; the Node wrapper's one dependency is koffi.
- **Errors instead of broken PDFs:** out-of-range sizes, widths, tables and images are rejected with an error
  and never written (limits in the table below).
- **Validated output:** every test PDF goes through `qpdf --check`, the Arlington model and content-stream
  checks, and seeded random-input tests; PDFs with an added font are checked with `qpdf --check` only,
  because the vendored Arlington models do not cover CID fonts. CI runs Rust, .NET, Node.js (24 and 26),
  Python (3.10 and 3.13), Java and Go (1.24 and stable) on pushes to `main` and on pull requests.
- **Source release only:** nothing is published to crates.io, NuGet, npm, PyPI or Maven. Go clients use
  `go get github.com/patcsy88/pdfgen/go@v0.7.0`.

### Release history

The latest release is [v0.7.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.7.0) (2026-12-01). Earlier ones are
[v0.5.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.5.0) (2026-11-29),
[v0.4.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.4.0) (2026-11-29),
[v0.3.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.3.0) (2026-11-29),
[v0.2.2](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.2) (2026-11-28),
[v0.2.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.1) (2026-11-28),
[v0.2.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.0) (2026-11-28) and
[v0.1.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.1.1) (2026-11-27). v0.2.0 was a minor release
because some input that v0.1.1 rendered is now rejected: see the limits in the first row. v0.2.1 adds no new
limits. v0.2.2 changed only the version and the README (a Threading section). v0.3.0 adds embedded TrueType fonts;
it is a minor release because the public Rust API gained `Block::FontText` and `Error::BadFont` (a `match` on
`Error` or `Block` that lists every variant must add an arm), and in Java a literal `null` as the font
argument of `addText` is now ambiguous. v0.4.0 adds per-document resource limits (see [Limits](#limits)); it is
a minor release because the public Rust API gained `Limits`, `Document::set_limits` and `Error::BadLimit` (a
`match` on `Error` that lists every variant must add an arm). At the default limits behavior is unchanged,
except that a rendered page's content never passes the content cap, where v0.3.0 could pass it by one line.
v0.5.0 adds document metadata (see [Metadata](#metadata)); it is a minor release because the public Rust API gained
`Metadata`, `Timestamp`, `Document::set_metadata` and `Error::BadMetadata` (a `match` on `Error` that lists every
variant must add an arm). A document that sets no metadata renders byte for byte as in v0.4.0.
Version 0.6.0 (headers, footers and page numbers, see [Headers, footers and page numbers](#headers-footers-and-page-numbers))
was never tagged: CI failed on its release commit, because a test wrote a custom-font PDF into a wrapper's
`test-output/`, which the Arlington check cannot validate. Its changes are in v0.7.0.
v0.7.0 adds headers, footers and page numbers, and hyperlinks and bookmarks (see [Hyperlinks and bookmarks](#hyperlinks-and-bookmarks));
it is a minor release because the public Rust API gained `Band`, `HeaderFooter`, `Document::set_header_footer`,
`Link`, `Block::Anchor`, `Block::Bookmark`, `Document::add_anchor`, `add_bookmark`, `link_last`, `Error::BadHeaderFooter`,
`Error::BadLink` and `Error::BadBookmark` (a `match` on `Error` or `Block` that lists every variant must add an arm).
A document that uses none of this renders byte for byte as in v0.5.0. The vendored Arlington models gained the
annotation, action, destination and outline models these use.
`git log v0.7.0..HEAD` lists anything pushed to `main` since.

| Area | In v0.1.1 | Added in v0.2.0 | Added in v0.2.1 | Added in v0.3.0 |
|---|---|---|---|---|
| Input limits | Text size at most 618.33 pt; column width above 8 pt; NaN, infinite and non-positive sizes and widths rejected; a table row taller than a page together with its header (`RowTooTall`); non-8-bit JPEG | Text and table font size at least 1; at most 256 columns; at most 10000 pages; at most 256 MiB of page content plus image data; JPEG at most 100 Mpx | | A font file at most 16 MiB; at most 64 fonts and 256 MiB of font files per document; used font files and the embedded subsets count toward the 256 MiB cap |
| JPEG | 8-bit baseline or progressive gray/RGB, embedded unchanged | Frame header length checked, an SOS marker required; second or unsupported frame headers and short segments rejected | | |
| Layout | | | A table header moves to the next page with its first row, so it is no longer drawn alone at the bottom of a page and repeated above that row | Text in an added font wraps by that font's advances; tables still use Helvetica |
| Fonts | The four built-in faces, WinAnsi, not embedded | | | `add_font` embeds a TrueType subset with a `ToUnicode` map: `pdfgen_doc_add_font` in the C ABI and a `CustomFont` handle in each wrapper; fonts whose `OS/2` `fsType` forbids embedding, subsetting or outlines are rejected |
| Memory | | Wrapping stops at what a page can hold, so a huge cell no longer allocates every line first; image bytes count toward the cap; a tiny image keeps a valid matrix | The content cap is checked after every line of a table cell, so one huge cell can pass it by about a line instead of a whole cell | |
| Native library lookup | | Python and Node use the `target/release` default only in a source checkout; `PDFGEN_LIB` is made absolute in Python, Node and Java; .NET loads from the assembly directory only | Python and Node use the default only for the real `<repo>/python/pdfgen` and `<repo>/node/src` layouts; a vendored copy anywhere else needs `PDFGEN_LIB` | |
| Handles and I/O | Go and Java no longer free a handle during a native call | Native handles guarded against copy and close races; Python `save()` keeps an existing file when the render fails; hostile `bytes`, `Uint8Array` or `Array` subclasses can no longer desync a length; .NET throws `ArgumentNullException` for a null row | | A font code from `pdfgen_doc_add_font` is unique in the process, so another document rejects it with `PDFGEN_ERR_ARG` |
| Dependency policy | | `cargo deny check` (licenses, advisories, bans, sources) in CI | | No new dependency: the TrueType parser is written in this repository, because `ttf-parser` fails `cargo deny` (RUSTSEC-2026-0192, unmaintained) |
| CI | | | Node tests on 24 and 26; checkouts do not persist the token; `tools/gen_fontdata.py --check` runs | |

## Prerequisites

| Tool | Needed for | Tested with |
|---|---|---|
| Rust (rustc + cargo) | everything | 1.100.0 |
| C and C++ compiler (`cc`, `c++`) | linking Rust binaries; the header test in `ffi/tests/c_header.rs` compiles C99 and C++17 | gcc and g++ 12.2 |
| `qpdf` | the tests call `qpdf --check` on every PDF they produce | 11.3.0 |
| [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) | license, advisory, ban and source checks | 0.22.1 |
| .NET SDK 10 | the wrapper and its tests | 10.0.404 |
| Node.js | the Node wrapper and its tests (`engines` is `>=24`) | 26.13.1 locally; CI runs 24 and 26: see [Use from Node.js](#use-from-nodejs) |
| Python 3 | the Python wrapper and its tests (`requires-python` is `>=3.10`); also regenerates font data | 3.11.2 |
| JDK 25 | the Java wrapper and its tests (`maven.compiler.release` is 25) | 25.0.5.1 (Microsoft build) |
| Maven | building and testing `java/` | 3.8.7 |
| Go | the Go wrapper and its tests (`go.mod` says `go 1.24`; needs `cc` for cgo) | 1.27.4 |

Debian/Ubuntu:

```bash
sudo apt install build-essential qpdf
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # then restart the shell
cargo install cargo-deny --locked
# .NET 10: add Microsoft's package feed, then
sudo apt install dotnet-sdk-10.0
```

.NET 8 went out of support on 2026-11-10; the projects target `net10.0`.

`Cargo.toml` declares `rust-version = "1.75"`. That number was chosen, not
measured: nothing here has been built with a compiler older than 1.100.

## Build and test

All commands run from the repository root.

```bash
# Rust: core + ffi tests (144 + 15). Needs qpdf on PATH.
cargo test --workspace

# License, advisory, ban and source checks against deny.toml.
cargo deny check

# The native library the .NET tests load. It must exist before `dotnet test`.
cargo build --release -p ffi            # -> target/release/libpdfgen_ffi.so
```

```bash
# Node.js: needs the release library above and qpdf on PATH.
cd node && npm ci && npm test           # writes node/test-output/*.pdf

# Arlington + content-stream checks over those PDFs (fails if the directory is empty).
cd .. && PDFGEN_CHECK_DIR=node/test-output cargo test -p pdfgen-core --test external_pdfs

# npm licenses: every package in the lockfile against the seven-license allowlist.
cd node && npm run license-check

# Python: needs the release library above and qpdf on PATH. Standard library only.
cd python && python3 -m unittest discover -s tests   # writes python/test-output/*.pdf
cd .. && PDFGEN_CHECK_DIR=python/test-output cargo test -p pdfgen-core --test external_pdfs

# Java: needs the release library above, JDK 25, Maven and qpdf on PATH.
cd java && mvn test                                  # writes java/test-output/*.pdf
cd .. && PDFGEN_CHECK_DIR=java/test-output cargo test -p pdfgen-core --test external_pdfs
cd java && python3 license-check.py                  # every Maven package, test scope included

# Go: needs the release library above, Go, a C compiler (cgo) and qpdf on PATH. Standard library only.
cd go && LD_LIBRARY_PATH=../target/release go test ./...   # writes go/test-output/*.pdf
cd .. && PDFGEN_CHECK_DIR=go/test-output cargo test -p pdfgen-core --test external_pdfs
cd go && ./license-check.sh                          # fails if any third-party module appears
python3 tools/abi-check.py                           # every wrapper declares the same C ABI as ffi/src/lib.rs
python3 tools/version-check.py                       # every manifest carries the workspace version in Cargo.toml
```

The .NET build fails with a clear message if that library is missing. NuGet
restores 13 test-only packages (MIT / Apache-2.0; listed in `dotnet/NOTICE.txt`). To keep the NuGet cache and
dotnet's per-user files inside this directory instead of `~/.nuget` and
`~/.dotnet`, set these first (`.dotnet-home/` is git-ignored):

```bash
export DOTNET_CLI_HOME="$PWD/.dotnet-home" NUGET_PACKAGES="$PWD/.dotnet-home/nuget"
cd dotnet && dotnet test
```

Do not override `HOME` for this: cargo and rustup look for the toolchain there and
fail with "no default toolchain" if it moves.

Test PDFs are left in `target/test-pdfs/` (Rust) and next to the test assembly
(`dotnet/PdfGen.Tests/bin/`), so you can open them.

## Continuous integration

`.github/workflows/ci.yml` runs on pushes to `main`, on pushes of tags `v*` and `go/v*`,
and on pull requests: one job each for Rust (tests, `tools/abi-check.py`,
`tools/version-check.py`, `tools/gen_fontdata.py --check`, `cargo deny check`), .NET, Node.js (24 and 26), Python (3.10 and
3.13), Java and Go (1.24 and stable). Each wrapper job builds the release library, runs
the wrapper's tests and, except .NET, the `external_pdfs` checks.
Every action is pinned to a commit SHA. The workflow passes `actionlint` and runs green on GitHub,
including the Temurin JDK 25 build, Python 3.10, and Node 24 and 26.

## Releasing

The version is `version` under `[workspace.package]` in `Cargo.toml`. To release, change
it there and in `Cargo.lock`, `node/package.json`, both version fields of
`node/package-lock.json`, `python/pyproject.toml`, the project's own `<version>` in
`java/pom.xml` and `<Version>` in `dotnet/PdfGen/PdfGen.csproj`. `core` and `ffi` inherit
it. Then run `python3 tools/version-check.py`; it exits 1 and lists every site that
differs. Nothing bumps the versions for you.

The Go module has no version in its source. Go clients take it from a git tag, and since
the module lives in `go/`, that tag must be `go/vX.Y.Z`. Push `vX.Y.Z` and `go/vX.Y.Z`
on the same commit; CI runs `tools/version-check.py --tag` on each and fails if the
tag differs from `Cargo.toml`. The `pdfgen.h` comment shows `0.1.0` only as an example
and is not checked. No package is published to crates.io, NuGet, npm, PyPI or Maven by
anything in this repository.

## Use from Rust

```rust
use pdfgen_core::{Document, Font, Image, Table};

fn main() -> Result<(), pdfgen_core::Error> {
    let mut doc = Document::new();
    doc.add_text("Quarterly report", Font::HelveticaBold, 20.0)
        .add_text("Totals by region.", Font::Helvetica, 11.0)
        .add_table(Table {
            column_widths: vec![80.0, 120.0],
            header: Some(vec!["Region".into(), "Total".into()]),
            rows: vec![vec!["North".into(), "1200".into()], vec!["South".into(), "900".into()]],
            font_size: 10.0,
        })
        .add_image(Image::gray(2, 2, vec![0, 85, 170, 255])?, 60.0)
        .add_page_break()
        .add_text("Appendix", Font::Courier, 10.0);
    std::fs::write("report.pdf", doc.render()?).unwrap();
    Ok(())
}
```

Page size is A4 (595 x 842 pt) with 50 pt margins. `Image::rgb` and `Image::gray`
take 8-bit pixels; `Image::jpeg` embeds a baseline or progressive gray/RGB JPEG
unchanged (CMYK is rejected).

### Text and fonts

The four standard faces `Helvetica`, `Helvetica-Bold`, `Courier` and `Courier-Bold` are not embedded; the
viewer supplies them. Their text is encoded as WinAnsi, so ASCII and Latin-1 work and every other character is
written as `?`. Widths come from Adobe's AFM files and are also written into each font's `/Widths` array, so
layout and the PDF agree.

### Added TrueType fonts

`Document::add_font(bytes)` takes a single TrueType font with `glyf` outlines and returns a `FontId` for
`add_text`. CFF/OpenType (`.otf`), collections (`.ttc`), WOFF and variable fonts are rejected with
`Error::BadFont`. Only the glyphs the document uses are embedded (a Type0/CIDFontType2 font with Identity-H
encoding and a `ToUnicode` map), and a font no text uses is not written. A character the font has no glyph for
is drawn as the font's glyph 0. Widths come from the font's `hmtx`.

- **Limits:** a font file of at most 16 MiB, at most 64 fonts per document, 256 MiB for all font files of a
  document, and the embedded data counts toward the 256 MiB content cap. These are the defaults and the
  ceilings; see [Limits](#limits) to lower them.
- **Licence:** the font's licence is your responsibility. A font whose `OS/2` `fsType` has the restricted
  (0x0002), no-subsetting (0x0100) or bitmap-only (0x0200) bit set is rejected.
- **No shaping:** no kerning, ligatures, bidirectional text or complex scripts (Arabic, Indic, Thai).
- **Tables** still use Helvetica and Helvetica-Bold.
- **Handles are per document.** A `FontId` works in the document that added it and in its clones; the wrappers
  reject a handle from another document before any native call.

```rust
let font = doc.add_font(std::fs::read("MyFont.ttf")?)?;
doc.add_text("Привет 中", font, 14.0).add_text("built-in", Font::Helvetica, 12.0);
```

The wrappers add the same call through `pdfgen_doc_add_font` in the C ABI:

```csharp
var font = doc.AddFont(File.ReadAllBytes("MyFont.ttf"));      // .NET
doc.AddText("Привет 中", font, 14f);
```

```js
const font = doc.addFont(readFileSync('MyFont.ttf'));          // Node.js
doc.addText('Привет 中', font, 14);
```

```python
font = doc.add_font(open("MyFont.ttf", "rb").read())            # Python
doc.add_text("Привет 中", font, 14)
```

```java
CustomFont font = doc.addFont(Files.readAllBytes(Path.of("MyFont.ttf")));   // Java
doc.addText("Привет 中", font, 14f);
```

```go
font, err := doc.AddFont(ttf)                                  // Go
err = doc.AddTextWithFont("Привет 中", font, 12)
```

### Limits

Since v0.4.0 each document has its own limits (v0.3.0 had them fixed at the values below), and a caller sets
each one to any value from its floor up to its ceiling. The default of every limit is its
ceiling, so a document that sets none behaves as before. Nothing can be set above a ceiling: the ceilings keep
the file under the 10^10 bytes the xref table can address and bound the work `render` and `add_font` do.

| Limit | Default and ceiling | Lowest value | Checked |
|---|---|---|---|
| Pages | 10000 | 1 | `render` |
| Content bytes: uncompressed page content, image data and the font files used, counted together | 256 MiB | 1 | `render`, and `add_font` for the font files held |
| Table columns | 256 | 1 | `render` |
| Fonts | 64 | 0 | `add_font` |
| Font file size | 16 MiB | 1 | `add_font` |

Set limits before `add_font`. Exceeding a limit makes `render` or `add_font` fail (`Error::TooLarge` for pages and
content bytes, `Error::BadDimension` for columns, `Error::BadFont` for the font limits; C error code `-4`). A
value outside the range, an unknown limit, or a lowered font limit that the fonts already added do not fit is
rejected and the old value stays (`Error::BadLimit`; C error code `-3`).

| Where | Set | Read | Limit ids |
|---|---|---|---|
| Rust | `Document::set_limits(Limits)` | `Document::limits()` | fields of `Limits` (`#[non_exhaustive]`: start from `Limits::default()`) |
| C ABI | `pdfgen_doc_set_limit(doc, id, value)` | `pdfgen_doc_get_limit(doc, id, &value)` | `PDFGEN_LIMIT_PAGES`, `_CONTENT_BYTES`, `_COLUMNS`, `_FONTS`, `_FONT_FILE_BYTES` (0 to 4) |
| .NET | `PdfDocument.SetLimit(PdfLimit, long)` | `GetLimit(PdfLimit)` | `PdfLimit.Pages`, `ContentBytes`, `Columns`, `Fonts`, `FontFileBytes` |
| Node.js | `doc.setLimit(Limit, value)` | `doc.getLimit(Limit)` | `Limit.Pages`, `ContentBytes`, `Columns`, `Fonts`, `FontFileBytes` |
| Python | `doc.set_limit(Limit, value)` | `doc.get_limit(Limit)` | `Limit.PAGES`, `CONTENT_BYTES`, `COLUMNS`, `FONTS`, `FONT_FILE_BYTES` |
| Java | `doc.setLimit(Limit, long)` | `doc.getLimit(Limit)` | `Limit.PAGES`, `CONTENT_BYTES`, `COLUMNS`, `FONTS`, `FONT_FILE_BYTES` |
| Go | `doc.SetLimit(Limit, uint64)` | `doc.GetLimit(Limit)` | `LimitPages`, `LimitContentBytes`, `LimitColumns`, `LimitFonts`, `LimitFontFileBytes` |

```rust
let mut limits = pdfgen_core::Limits::default();
limits.max_pages = 100;
limits.max_content_bytes = 8 << 20;
doc.set_limits(limits)?;
```

The JPEG pixel cap (100 Mpx) is not configurable.

### Metadata

Since v0.5.0 a document can carry a title, author, subject, keywords, creator, producer, language, creation date and
modification date, in the Rust core, the C ABI and all five wrappers; v0.4.0 has no metadata API (design:
`docs/design/metadata.md`).

`render` writes only what was set:

- **XMP stream:** every text field, the language and both dates, in an uncompressed UTF-8 metadata stream that the
  catalog references as `/Metadata`. PDF 2.0 prefers it to the Info dictionary.
- **Info dictionary:** only `/CreationDate` and `/ModDate`, the two keys PDF 2.0 does not deprecate, and only if a
  date is set. A zero offset is written `Z`.
- **Catalog `/Lang`:** the language.

Nothing is written unless set. A document that sets no metadata renders byte for byte as before (no new
objects, no new keys), and no value comes from the clock, the environment or the user name, so the output stays
deterministic; `producer` is not filled in either. The new objects follow the last page, so no existing object
number moves.

| Field | Content | XMP property | Info or catalog |
|---|---|---|---|
| Title | text | `dc:title` | |
| Author | text | `dc:creator` | |
| Subject | text | `dc:description` | |
| Keywords | text, one string | `pdf:Keywords` | |
| Creator | text: the tool that made the content | `xmp:CreatorTool` | |
| Producer | text: the library that wrote the PDF | `pdf:Producer` | |
| Language | BCP 47 tag | `dc:language` | catalog `/Lang` |
| Created | date | `xmp:CreateDate` | `/CreationDate` |
| Modified | date | `xmp:ModifyDate` and `xmp:MetadataDate` | `/ModDate` |

Each value is checked when it is set, not at `render`:

- **Text fields:** 1 byte to 64 KiB (65536 bytes) of UTF-8, with no control character except TAB, LF and CR and no
  U+FFFE or U+FFFF. Markup characters (`& < > " '`) are escaped in the XMP stream.
- **Language:** the shape of a BCP 47 tag, `[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*` and at most 35 characters, such as
  `en` or `en-GB`. `en_GB` is rejected. It is not checked against the IANA registry.
- **Dates:** `YYYY-MM-DDTHH:MM:SS` followed by `Z`, `+HH:MM` or `-HH:MM`, a date that exists (year 1 to 9999, leap
  years included), a time from 00:00:00 to 23:59:59, an offset under 24 hours. No fractions: the typed date
  methods below truncate them.

A rejected value is `Error::BadMetadata` in Rust and C error code `-3` through the C ABI (`-2` for invalid UTF-8,
`-1` for a NULL document), and the old value stays. In the C ABI and the wrappers, NULL or `""` clears a field; in
Rust `Metadata` uses `None`, and `Some("")` is rejected. There is no getter in the C ABI or the wrappers, because
the caller knows what it set; Rust has `Document::metadata()`. Set metadata before `render`: it writes what is
set at that moment, and the document can be changed and rendered again.

| Where | Set | Dates | Field ids |
|---|---|---|---|
| Rust | `Document::set_metadata(Metadata)`, read with `Document::metadata()` | `Timestamp::new(..)`, `Timestamp::parse(&str)` | fields of `Metadata` (`#[non_exhaustive]`: start from `Metadata::default()`) |
| C ABI | `pdfgen_doc_set_metadata(doc, field, value)` | ISO 8601 string as `value` | `PDFGEN_META_TITLE`, `_AUTHOR`, `_SUBJECT`, `_KEYWORDS`, `_CREATOR`, `_PRODUCER`, `_LANGUAGE`, `_CREATED`, `_MODIFIED` (0 to 8) |
| .NET | `PdfDocument.SetMetadata(PdfMetadataField, string?)` | `SetCreated(DateTimeOffset?)`, `SetModified(DateTimeOffset?)`; `null` clears | `PdfMetadataField.Title`, `Author`, `Subject`, `Keywords`, `Creator`, `Producer`, `Language`, `Created`, `Modified` |
| Node.js | `doc.setMetadata(MetadataField, value)` | `setCreated(Date)`, `setModified(Date)`; written as UTC `Z`; an invalid `Date` throws `RangeError`; `null` clears | `MetadataField.Title`, `Author`, `Subject`, `Keywords`, `Creator`, `Producer`, `Language`, `Created`, `Modified` |
| Python | `doc.set_metadata(MetadataField, value)` | `set_created(datetime)`, `set_modified(datetime)`; a naive `datetime` raises `ValueError`; `None` clears | `MetadataField.TITLE`, `AUTHOR`, `SUBJECT`, `KEYWORDS`, `CREATOR`, `PRODUCER`, `LANGUAGE`, `CREATED`, `MODIFIED` |
| Java | `doc.setMetadata(MetadataField, String)` | `setCreated(OffsetDateTime)`, `setModified(OffsetDateTime)`; `null` clears | `MetadataField.TITLE`, `AUTHOR`, `SUBJECT`, `KEYWORDS`, `CREATOR`, `PRODUCER`, `LANGUAGE`, `CREATED`, `MODIFIED` |
| Go | `doc.SetMetadata(MetadataField, string)` | `SetCreated(time.Time)`, `SetModified(time.Time)`; the zero `time.Time` clears | `MetadataTitle`, `MetadataAuthor`, `MetadataSubject`, `MetadataKeywords`, `MetadataCreator`, `MetadataProducer`, `MetadataLanguage`, `MetadataCreated`, `MetadataModified` |

Every wrapper turns a typed date into the ISO string itself, with the date's own offset (`Z` for offset zero; Node
writes UTC) and fractional seconds truncated, not rounded. An offset with a seconds part (Java and Go zones can
have one) is cut toward zero to whole minutes and the local time adjusted so the instant is kept; Python raises
`ValueError` for one, and .NET and Node cannot express one. A year outside 1 to 9999 is not special-cased: the
native error comes back.

```rust
use pdfgen_core::{Metadata, Timestamp};

let mut meta = Metadata::default();
meta.title = Some("Quarterly report".into());
meta.author = Some("Finance team".into());
meta.language = Some("en-GB".into());
meta.created = Some(Timestamp::parse("2026-11-29T14:45:26+08:00")?);
doc.set_metadata(meta)?;
```

### Headers, footers and page numbers

Since v0.7.0 (built as 0.6.0, which was never tagged) a page can carry up to three one-line texts (left, centre, right) in a header band and three in a footer band, drawn inside the
50 pt margin: the header baseline is 30 pt below the top edge, the footer baseline 30 pt above the bottom edge. The
body text area does not change, and a document that sets no text renders as before. A text is at most 1024 bytes
of UTF-8 with no control character except TAB (drawn as a space), and may hold `{page}` (the page number),
`{pages}` (the number of the last page: first page number plus the page count minus 1), `{{` and `}}` (a literal
`{` and `}`); any other `{` or `}` is rejected. Each band has one font (a built-in face or an added font of the same
document, default Helvetica) and one size (1 to 20 pt, default 9). `render` fails if the slots of a band overlap on
some page or one is wider than 495 pt. Page numbering can start above 1 (up to 1000000), and the first page can be
left without header and footer; its number still counts.

A rejected value is error code `-3` through the C ABI (`-2` for invalid UTF-8, `-1` for a NULL document) and the old
value stays; an overlap found by `render` is code `-4`. In the C ABI and the wrappers, NULL or `""` clears a slot.
There is no getter in the C ABI or the wrappers; Rust has `Document::header_footer()`.

| Where | Texts | Band font and size | Numbering |
|---|---|---|---|
| Rust | `Document::set_header_footer(HeaderFooter)`: fields `header` and `footer` (`Band` with `left`, `center`, `right`) | `Band::font`, `Band::size` | `HeaderFooter::first_page_number`, `skip_first_page` |
| C ABI | `pdfgen_doc_set_page_text(doc, slot, text)`; `PDFGEN_SLOT_HEADER_LEFT`, `_HEADER_CENTER`, `_HEADER_RIGHT`, `_FOOTER_LEFT`, `_FOOTER_CENTER`, `_FOOTER_RIGHT` (0 to 5) | `pdfgen_doc_set_page_band_style(doc, band, font, size)`; `PDFGEN_BAND_HEADER`, `PDFGEN_BAND_FOOTER` | `pdfgen_doc_set_page_numbering(doc, first_page_number, skip_first_page)` |
| .NET | `SetPageText(PdfPageSlot, string?)` | `SetPageBandStyle(PdfBand, PdfFont or PdfCustomFont, float)` | `SetPageNumbering(uint, bool)` |
| Node.js | `setPageText(PageSlot, text)` | `setPageBandStyle(Band, font, size)` | `setPageNumbering(firstPageNumber, skipFirstPage)` |
| Python | `set_page_text(PageSlot, text)` | `set_page_band_style(Band, font, size)` | `set_page_numbering(first_page_number, skip_first_page)` |
| Java | `setPageText(PageSlot, String)` | `setPageBandStyle(PageBand, Font or CustomFont, float)` | `setPageNumbering(long, boolean)` |
| Go | `SetPageText(PageSlot, string)` | `SetPageBandStyle(Band, Font, float32)`, `SetPageBandStyleWithFont(Band, *CustomFont, float32)` | `SetPageNumbering(uint32, bool)` |

```rust
use pdfgen_core::HeaderFooter;

let mut hf = HeaderFooter::default();
hf.header.left = Some("Quarterly report".into());
hf.footer.center = Some("Page {page} of {pages}".into());
hf.skip_first_page = true;
doc.set_header_footer(hf)?;
```

### Hyperlinks and bookmarks

Since v0.7.0. A text block or an image can be made a link, to
an external address or to a named place in the same document, and a document can carry bookmarks, the outline a
viewer shows beside the pages. A document that uses none of this renders as before.

- **Anchors and bookmarks** are markers in the flow. Add one *before* the block it names: its place is the top of the
  next thing laid out (the first line of the next text block, the first row of a table, the top of an image), on
  whichever page that falls. An anchor name is 1 to 64 bytes of `A-Z a-z 0-9 . _ -` and unique. A bookmark has a
  title (1 to 1024 bytes, no control character except TAB, LF and CR) and a level from 1 to 8: the first is level 1
  and each next one is at most one deeper than the one before. A bad name, a repeated name, a bad title or a level
  jump is found by `render`.
- **Links** attach to the most recently added text or image block, which becomes clickable as a whole (there are no
  links on part of a text, in table cells, headers or footers). A URI is 1 to 2048 bytes of printable ASCII
  (percent-encode a space or a non-ASCII character) with the scheme `http`, `https` or `mailto`; `javascript:`,
  `file:` and the rest are rejected. A link to an anchor may come before or after the anchor; `render` fails if there
  is no such anchor. Nothing is drawn: a link has no colour or underline, so style the text yourself if it must look
  clickable. Links carry no alternative text and are not tagged (PDF/UA).
- **Bookmarks open the panel:** a document with bookmarks gets `/PageMode /UseOutlines`, and every bookmark with
  children is open.
- The annotations and bookmarks count against the content limit (`max_content_bytes`).

A rejected link is error code `-3` through the C ABI (`-2` for invalid UTF-8, `-1` for a NULL pointer) and leaves the
document unchanged; the problems only `render` can see are code `-4`. The bookmark level is checked at once through
the C ABI and the wrappers (`-3`), and again by `render` in Rust.

| Where | Anchor | Bookmark | Link to the last block |
|---|---|---|---|
| Rust | `add_anchor(name)` | `add_bookmark(title, level)` | `link_last(Link::Uri(..))`, `link_last(Link::Anchor(..))` |
| C ABI | `pdfgen_doc_add_anchor(doc, name)` | `pdfgen_doc_add_bookmark(doc, title, level)` | `pdfgen_doc_link_last(doc, kind, target)`; `PDFGEN_LINK_URI`, `PDFGEN_LINK_ANCHOR` |
| .NET | `AddAnchor(string)` | `AddBookmark(string, int)` | `LinkLastToUri(string)`, `LinkLastToAnchor(string)` |
| Node.js | `addAnchor(name)` | `addBookmark(title, level)` | `linkLastToUri(uri)`, `linkLastToAnchor(name)` |
| Python | `add_anchor(name)` | `add_bookmark(title, level)` | `link_last_to_uri(uri)`, `link_last_to_anchor(name)` |
| Java | `addAnchor(String)` | `addBookmark(String, int)` | `linkLastToUri(String)`, `linkLastToAnchor(String)` |
| Go | `AddAnchor(string)` | `AddBookmark(string, int)` | `LinkLastToURI(string)`, `LinkLastToAnchor(string)` |

```rust
use pdfgen_core::{Document, Font, Link};

let mut doc = Document::new();
doc.add_bookmark("Contents", 1).add_anchor("contents");
doc.add_text("Contents", Font::HelveticaBold, 16.0);
doc.add_text("Project home page", Font::Helvetica, 12.0);
doc.link_last(Link::Uri("https://example.com/project".into()))?;
doc.add_text("Back to the contents", Font::Helvetica, 12.0);
doc.link_last(Link::Anchor("contents".into()))?;
```

## Use from .NET

```csharp
using PdfGen;

using var doc = new PdfDocument();
doc.AddText("Quarterly report", PdfFont.HelveticaBold, 20f);

using var table = new PdfTable(new[] { 80f, 120f }, 10f);
table.SetHeader("Region", "Total").AddRow("North", "1200");
doc.AddTable(table);          // copies the table; you still dispose it

doc.Save("report.pdf");       // or: byte[] pdf = doc.Render();
```

Failures throw `PdfException` with the native message and the C error code in
`Code`. `PdfDocument` is not thread-safe for concurrent builds; use one per thread. `Dispose` and the
finalizer wait for a native call in flight on another thread. The native library
must be next to your assembly: it is loaded from the assembly directory only, not from the loader path
or `PATH` (on Linux a copy on `LD_LIBRARY_PATH` is not found). The test project copies it
from `target/release/`.

## Use from Python

The wrapper in `python/pdfgen/` loads `libpdfgen_ffi.so` with `ctypes` (standard
library, no third-party dependencies), the same C ABI the .NET and Node wrappers use.

```python
from pdfgen import PdfDocument, PdfTable, Font

with PdfDocument() as doc:
    doc.add_text("Quarterly report", Font.HELVETICA_BOLD, 20)

    with PdfTable([80, 120], 10) as table:
        table.set_header("Region", "Total").add_row("North", "1200")
        doc.add_table(table)          # copies the table; you still close it

    doc.save("report.pdf")            # or: pdf_bytes = doc.render()
```

Failures raise `PdfError` with the native message and the C error code in `code`.
Arguments ctypes would silently mangle (NUL in a string, an out-of-range unsigned
integer) raise `ValueError` before reaching the library. Use `with` or `close()` to
free native memory; a finalizer frees anything left over. A closed object raises
`ValueError`. The library path defaults to `target/release/libpdfgen_ffi.so` in this
repository, found relative to the package source, and only when the package sits in a source
checkout; any other copy raises `OSError` on import. Run from a checkout (for example
`PYTHONPATH=python`), or set `PDFGEN_LIB` to load the library from elsewhere (a relative path is
resolved against the current directory); a `pip install ./python` copy has no repository next to it and
needs `PDFGEN_LIB`. CI runs the tests on Python 3.10 and 3.13; locally they ran on Python 3.11.2.

The Python tests write every PDF to `python/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks run
separately over that directory with the `external_pdfs` test shown under Build and
test.

## Use from Java

The wrapper in `java/` calls `libpdfgen_ffi.so` through the Panama foreign function
API (`java.lang.foreign`, final since Java 22), the same C ABI the other wrappers
use. It has no runtime dependencies; TestNG is test scope only.

```java
import io.github.patcsy88.pdfgen.*;

try (PdfDocument doc = new PdfDocument()) {
    doc.addText("Quarterly report", Font.HELVETICA_BOLD, 20);

    try (PdfTable table = new PdfTable(new float[] {80, 120}, 10)) {
        table.setHeader("Region", "Total").addRow("North", "1200");
        doc.addTable(table);          // copies the table; you still close it
    }

    doc.save(Path.of("report.pdf"));  // or: byte[] pdf = doc.render();
}
```

Failures throw `PdfException` with the native message and the C error code in
`code()`. Arguments the C layer would mangle (a NUL in a string, a negative value for
an unsigned parameter) throw `IllegalArgumentException` before the call, and null
arguments throw `NullPointerException`. Use try-with-resources or `close()` to free
native memory; a `Cleaner` frees anything left over. A closed object throws
`IllegalStateException`. A document or table is not thread-safe for concurrent builds; use one per thread.
`close()` waits for a native call in flight on another thread.

The library is not searched for: set `PDFGEN_LIB` to its path (a relative path is resolved against the
current directory), or the first call throws
`UnsatisfiedLinkError`. Surefire sets it to `target/release/libpdfgen_ffi.so`; override with
`-Dpdfgen.lib=...`. The Surefire
configuration passes `--enable-native-access=ALL-UNNAMED` to the JVM; running without
that flag was not tested. The build sets `maven.compiler.release` to 25, and the tests
ran on JDK 25 only (Temurin in CI, Microsoft build 25.0.5.1 locally); the API is final from Java 22, but 22 to 24 are untested. On
Debian with Microsoft's package feed: `sudo apt install msopenjdk-25 maven`.

The Java tests (27) write every PDF to `java/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks run
separately over that directory with the `external_pdfs` test shown under Build and
test. `license-check.py` reads each resolved package's license from its POM and
exits 1 unless it is one of the seven allowed licenses.

## Use from Go

The module in `go/` links `libpdfgen_ffi.so` through cgo, the same C ABI the other
wrappers use. It has no third-party modules: `go.mod` has no `require` lines and there
is no `go.sum`.

```go
import pdfgen "github.com/patcsy88/pdfgen/go"

doc, err := pdfgen.NewDocument()
if err != nil {
	log.Fatal(err)
}
defer doc.Close()

doc.AddText("Quarterly report", pdfgen.HelveticaBold, 20)

table, _ := pdfgen.NewTable([]float32{80, 120}, 10)
defer table.Close()
table.SetHeader("Region", "Total")
table.AddRow("North", "1200")
doc.AddTable(table) // copies the table; you still close it

if err := doc.Save("report.pdf"); err != nil { // or: pdf, err := doc.Render()
	log.Fatal(err)
}
```

Every method that can fail returns an `error`; check it (the example drops some for
brevity). Native failures are `*pdfgen.Error` with the native message and the C error
code in `Code`. A NUL in a string is rejected before the call, and a closed object
returns `pdfgen.ErrClosed`. `Close` is safe to call twice, and a cleanup frees anything
left unclosed. A document or table must not be built from several goroutines at once; use one per
goroutine. `Close` is safe from any goroutine, waits for a call in flight, and copying a `Document` or
`Table` value shares one handle instead of double-freeing.

The library keeps its last error message per OS thread, so each failing call and the
read of its message run on one locked OS thread. The test
`TestErrorMessagesDoNotLeakBetweenGoroutines` exercises this under 16 goroutines.

The cgo link flags add `target/release/` of this repository to the linker search path
only. They set no rpath, which would bake this build directory into every binary and let
the loader pick it over system directories. `go test` and any binary built here need the
library on the loader path at run time, e.g. `LD_LIBRARY_PATH=target/release`.
The tests ran on Go 1.27.4 locally, also under `-race`; CI runs Go 1.24, the `go 1.24` directive's floor, and the
current stable release. Only Linux is declared in the cgo flags.

The Go tests (28) write every PDF to `go/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks run
separately over that directory with the `external_pdfs` test shown under Build and
test.

## Use from Node.js

The wrapper in `node/` loads `libpdfgen_ffi.so` through [koffi](https://koffi.dev)
(MIT), the same C ABI the .NET wrapper uses. It is an ES module with no build step.

```js
import { writeFileSync } from 'node:fs';
import { PdfDocument, PdfTable, Font } from './node/src/index.js';

using doc = new PdfDocument();
doc.addText('Quarterly report', Font.HelveticaBold, 20);

using table = new PdfTable([80, 120], 10);
table.setHeader('Region', 'Total').addRow('North', '1200');
doc.addTable(table);              // copies the table; you still dispose it

writeFileSync('report.pdf', doc.render());   // render() returns a Buffer
```

Failures throw `PdfError` with the native message and the C error code in `code`.
A non-string argument, or a string containing a NUL (which the C layer would
silently truncate), throws `TypeError` before the call.
Call `dispose()` (or use `using`) to free native memory; a finalizer frees anything
left over. The library path defaults to `target/release/libpdfgen_ffi.so` in this
repository, and only when the package sits in a source checkout (importing it from any other copy
throws); set `PDFGEN_LIB` to load it from elsewhere (a relative path is resolved against the current
directory).

CI runs the Node tests on Node 24 and 26; locally they ran on Node 26.13.1. `package.json` declares
`"node": ">=24"`.

The Node tests write every PDF to `node/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks are Rust
code, so they run separately over that directory with the `external_pdfs` test shown
under Build and test.

## Threading

The rule is the same in every language, because all five wrappers call the one Rust engine
through the C ABI: the library is thread-safe, documents and tables are not, and independent
documents can be built at the same time.

- **Library:** documents share no mutable state. The only process-wide data is the read-only
  font metrics, so separate documents can be built and rendered at the same time on separate
  threads, with no locking on your side.
- **Document or table:** do not build one from several threads at once. Create one per thread
  (per goroutine in Go, per worker in Node.js). An object can move to another thread between
  calls, but two threads must not use it at the same time.
- **Closing:** in .NET, Python, Java and Go, closing or disposing from another thread, and the
  finalizer or cleaner, waits for a native call in flight on that object instead of freeing
  memory under it. C callers must make sure no call is in flight before `*_free`.
- **Errors:** the last error message is kept per OS thread. The wrappers read it on the thread
  that made the failing call (Go locks the OS thread for this). C callers must call
  `pdfgen_last_error()` on the same thread.
- **Python:** native calls go through `ctypes.CDLL`, which releases the GIL, so documents on
  separate threads render in parallel.
- **Node.js:** each worker thread creates and renders its own documents. A document belongs to
  the worker that created it.

There is no generator or factory object: each `PdfDocument` (or `Document` in Rust and Go) is
already independent of every other.

## C ABI

Library name `pdfgen_ffi`. C and C++ programs include `ffi/include/pdfgen.h`, which is
written by hand: it declares every exported function, the `PDFGEN_ERR_*` codes and the
`PDFGEN_FONT_*` codes, and documents ownership and error behavior. Link with
`-L target/release -lpdfgen_ffi`. The header has been compiled as C99 and C++17 with
`-Wall -Wextra -Wpedantic -Werror` by gcc 12.2 only; it has not been built on Windows
or macOS, or with clang or MSVC.

`ffi/tests/c_header.rs` compiles `ffi/tests/c/smoke.c` against the header as C99 and as
C++17, links it to the library cargo just built, runs it, and checks the PDF it writes
with `qpdf --check`. It runs under `cargo test --workspace`.

The functions are also declared in `ffi/src/lib.rs` and, as P/Invoke, in
`dotnet/PdfGen/Native.cs`, for koffi in `node/src/native.js`, for ctypes in
`python/pdfgen/_native.py`, for the Java foreign function API in
`java/src/main/java/io/github/patcsy88/pdfgen/Native.java`, and for cgo in the comment
above `import "C"` in `go/pdfgen.go`.

`tools/abi-check.py` compares the name, argument count and argument widths (pointer,
32-bit, 64-bit, float) of every function across the Rust source, the header and the
five wrapper declarations, and exits 1 on any difference. For the header only, it also
compares the `PDFGEN_*` values with the constants in `ffi/src/lib.rs` and the order of
`Font::ALL`. It does not compare signedness or pointee types, and it does not check the
constants that each wrapper declares for itself.

- Handles are opaque pointers. Free each with its matching `*_free`; passing NULL
  to a `*_free` function is a no-op.
- Functions returning `int` return `0` on success and a negative code on failure:
  `-1` null pointer, `-2` invalid UTF-8, `-3` bad argument, `-4` error from the
  core (for example a row with more cells than columns, reported at render),
  `-5` internal panic (panics never cross the boundary).
- `pdfgen_last_error()` returns the message for the calling thread, valid until the
  next call on that thread. Do not free it.
- Strings are NUL-terminated UTF-8. Font codes: `0` Helvetica, `1` Helvetica-Bold,
  `2` Courier, `3` Courier-Bold.
- `pdfgen_doc_render` hands back a buffer; release it with
  `pdfgen_buffer_free(data, len)` using the same length.

| Function | Purpose |
|---|---|
| `pdfgen_version()` | static version string |
| `pdfgen_doc_new()` / `pdfgen_doc_free(doc)` | create / destroy a document |
| `pdfgen_doc_add_text(doc, text, font, size)` | add wrapped text |
| `pdfgen_doc_add_page_break(doc)` | force a new page |
| `pdfgen_doc_add_image_raw(doc, w, h, channels, data, len, width_pt)` | 8-bit RGB (`3`) or gray (`1`) |
| `pdfgen_doc_add_image_jpeg(doc, data, len, width_pt)` | embed a JPEG |
| `pdfgen_table_new(widths, ncols, font_size)` / `pdfgen_table_free(t)` | table builder; NULL on error |
| `pdfgen_table_set_header(t, cells, n)` / `pdfgen_table_add_row(t, cells, n)` | fill the table |
| `pdfgen_doc_add_table(doc, t)` | copy the table into the document |
| `pdfgen_doc_set_limit(doc, id, value)` / `pdfgen_doc_get_limit(doc, id, &value)` | lower or read one per-document limit (`PDFGEN_LIMIT_*`) |
| `pdfgen_doc_set_metadata(doc, field, value)` | set or clear (NULL or `""`) one metadata field (`PDFGEN_META_*`); the dates are ISO 8601 strings |
| `pdfgen_doc_add_anchor(doc, name)` / `pdfgen_doc_add_bookmark(doc, title, level)` | name a place; add an outline entry for the place of the next content |
| `pdfgen_doc_link_last(doc, kind, target)` | make the last text or image block a link (`PDFGEN_LINK_URI`, `PDFGEN_LINK_ANCHOR`) |
| `pdfgen_doc_render(doc, &data, &len)` / `pdfgen_buffer_free(data, len)` | produce the PDF bytes |

## Regenerating font data

`core/src/fontdata.rs` is generated. After changing `core/afm/` or the font list in
`tools/gen_fontdata.py`:

```bash
python3 tools/gen_fontdata.py           # rewrite the file
python3 tools/gen_fontdata.py --check   # exit 1 with a diff if it is stale
```

The script refuses to run if `core/afm/LICENSE` is missing. Adding a font also
means adding it to `Font` and `Font::metrics` in `core/src/lib.rs`.

## What is and is not validated

Every PDF the tests produce (written to `target/test-pdfs/`) goes through three
layers, all inside `cargo test`, plus an optional fourth:

1. **`qpdf --check`**: syntax, xref, stream lengths, stream decoding.
2. **Arlington PDF Model** (`core/tests/common/mod.rs`): the PDF is parsed with
   `lopdf` and walked from the trailer. Each object is checked against the PDF
   Association's machine-readable model of ISO 32000-2, vendored in
   `core/tests/arlington/`. The checks cover key types, required keys (with
   inheritance), direct versus indirect references, allowed values,
   `SinceVersion` and `DeprecatedIn` against PDF 2.0, keys the model doesn't
   define, and special-case predicates. A predicate the checker can't evaluate, a
   link to a model that isn't vendored, or an object not reachable from the
   trailer is reported as an error, never skipped.
3. **Content streams** (`core/tests/common/content.rs`): each operator is checked
   against the PDF operator table, with operand count and types, the
   graphics-object state machine (ISO 32000-2 Figure 9), and balanced `q`/`Q`,
   `BT`/`ET` and marked content. Resource names for `Tf`, `Do`, `gs`, `cs`, `sh`
   and `BDC` must resolve, and shown bytes must fall within the font's
   `FirstChar`..`LastChar`.
4. **pdfcpu strict mode** (optional, needs pdfcpu installed): run
   `tools/validate-pdfcpu.sh` after `cargo test`.

Both checkers have tests of their own: valid files that must pass and seeded
violations that must be reported.

### Randomised input tests

`core/tests/fuzz.rs` is part of `cargo test`. It is a seeded generator, not a
coverage-guided fuzzer: it builds random documents (text with parentheses,
backslashes, control characters and non-Latin-1 characters; tables with zero
columns, too many cells and very narrow columns; raw and JPEG images; page breaks;
and NaN, infinite, zero, negative and huge sizes and widths) and 10 times as many
mutated JPEG headers. For every input `render` must not panic, must return `Ok` or
one of the documented errors, and every file it returns must pass layers 2 and 3
above. One document in 20 also goes through `qpdf --check`, except documents that
hold a header-only JPEG, which qpdf cannot decode.

The defaults (seed 1, 300 documents, 3000 JPEG mutations) take about 12 s in a debug
build. A failure prints the seed and iteration. For a longer run:

```bash
PDFGEN_FUZZ_SEED=7 PDFGEN_FUZZ_ITERS=3000 cargo test -p pdfgen-core --release --test fuzz
```

Its first run found that `render` wrote `NaN`, `inf`, 1e30 coordinates and negative
scales into content streams when a text size, column width or image width had such a
value; the content-stream check reported them. `render` now returns
`Error::BadDimension` instead; the limits are in the `Document::render` doc comment
and `ffi/include/pdfgen.h`. These checks happen at render time, so
`pdfgen_doc_add_text` and the wrappers still accept a size such as 5000 and fail
later, in `render`, with the code for a core error.

What it does not do: it does not explore code paths by coverage, it does not fuzz the
C ABI (null and dangling pointers, bad lengths) or any wrapper, and no input comes
from a real-world corpus. It has run only on Linux x86-64 with Rust 1.100.0.

Limits, so "passes" isn't read as "certified":

- **Model subset:** only the 18 Arlington models reachable from objects this
  writer emits are vendored. A new object kind fails the check until its model is
  added.
- **Arlington's own scope:** Arlington doesn't cover every prose rule in ISO
  32000-2.
- **Operator table:** written from the standard's operator summary, not checked
  line by line against the normative text.
- **pdfcpu:** its documentation calls its PDF 2.0 validation "rudimentary".
- **Rendering:** not tested.
- **JPEG decode:** only a grayscale JPEG goes through the full `qpdf` decode;
  RGB JPEG is tested for header parsing only.

### Installing pdfcpu (optional)

pdfcpu 0.16.4 needs Go 1.26. Debian 12 ships Go 1.19 (1.23 in backports), so
use the prebuilt release instead of apt:

```bash
curl -LO https://github.com/pdfcpu/pdfcpu/releases/download/v0.16.4/pdfcpu_0.16.4_Linux_x86_64.tar.xz
curl -LO https://github.com/pdfcpu/pdfcpu/releases/download/v0.16.4/checksums.txt
sha256sum --ignore-missing -c checksums.txt
tar -xf pdfcpu_0.16.4_Linux_x86_64.tar.xz
install -D "$(find . -name pdfcpu -type f -perm -u+x | head -1)" ~/.local/bin/pdfcpu
pdfcpu version
```

## Licenses

| Component | License |
|---|---|
| pdfgen (this repository) | MIT OR Apache-2.0 |
| `miniz_oxide` 0.8.9 (Flate compression) | MIT OR Zlib OR Apache-2.0 |
| `adler2` 2.0.1 (via `miniz_oxide`) | 0BSD OR MIT OR Apache-2.0 |
| `lopdf` 0.42.0 (tests only, dev-dependency) | MIT |
| `lopdf`'s dependencies (tests only), including `miniz_oxide` 0.9.1 | mostly MIT and/or Apache-2.0; `encoding_rs` also BSD-3-Clause and the `unicode-*` crates also Unicode-3.0; checked by `cargo deny` |
| Arlington PDF Model TSV subset (`core/tests/arlington/`, tests only) | Apache-2.0, `LICENSE` and `NOTICE.txt` kept beside the files, source commit in `SOURCE.txt` |
| pdfcpu (optional external tool, not shipped) | Apache-2.0 |
| Adobe core-14 AFM files (`core/afm/`) | Adobe's own notice, in `core/afm/LICENSE`: use, copy and distribute for any purpose if all copyright notices are kept and the AFM files are never distributed without that `LICENSE` file |
| NuGet test packages (13) | MIT or Apache-2.0; see `dotnet/NOTICE.txt` (`xunit.abstractions` 2.0.3 is Apache-2.0 by reference, see there) |
| Python wrapper (`python/`) | no third-party packages; standard-library `ctypes` only |
| Java wrapper (`java/`) | no runtime dependencies; `java.lang.foreign` only |
| Maven test packages (4: `testng` 7.11.0, `jcommander` 1.83, `slf4j-api` 2.0.16, `jquery` 3.7.1) | Apache-2.0, Apache-2.0, MIT, MIT; test scope only, none shipped |
| Go wrapper (`go/`) | no third-party modules; standard library and cgo only |
| `koffi` 3.3.8 (Node wrapper, shipped dependency) | MIT |
| `@koromix/koffi-linux-x64` 3.3.8 (koffi's prebuilt binary, shipped dependency) | MIT |

`cargo deny check licenses` covers the Rust crates only. It cannot see the AFM
files, the NuGet packages, the npm packages or the Maven packages. The Maven build
plugins are not covered by `java/license-check.py`. `go/license-check.sh` only
confirms that the Go module has no third-party modules. The built shared library
links dynamically against glibc and `libgcc_s` (`ldd target/release/libpdfgen_ffi.so`).

`node/license-check.mjs` reads the `license` field of every package in
`package-lock.json` (`koffi` and its 20 optional platform binaries, 21 in all) and
exits 0 only if each is on the seven-license allowlist. It trusts the registry's
field; it does not read license files. An `AND`, `WITH` or missing license fails. The
node project has no dev dependencies.
