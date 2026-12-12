# pdfgen

Small PDF report generator in Rust with a C ABI and wrappers for .NET, Node.js, Python, Java and Go. It lays out
wrapped text, tables (repeating header row across pages), RGB/gray/JPEG/PNG images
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
| `deny.toml` | license allowlist, ban and source policy, and the advisory policy for `cargo deny`: vulnerabilities, yanked releases, and unmaintained or unsound crates anywhere in `Cargo.lock`, with one ignore (RUSTSEC-2026-0192, `ttf-parser`, reached only through the test-only `lopdf`) |

## Key features

- **Layout:** wrapped text, tables whose header row repeats across pages, RGB, gray, JPEG and PNG images, SVG vector
  graphics, and explicit page breaks, on A4 pages with 50 pt margins unless the page is set. The output is PDF 2.0 and byte-identical for
  identical input (an [encrypted](#encryption) file differs on every render).
- **Fonts:** the twelve Latin faces of the PDF core 14 (Helvetica, Courier and Times, each regular, bold, and slanted
  or bold slanted) in WinAnsi (ASCII and Latin-1; any other
  character is written as `?`; nothing is embedded; widths come from Adobe's AFM files), or a TrueType font
  you add: subset to the glyphs used, embedded, any Unicode character the font has is written and copyable.
  No text shaping (no kerning, ligatures, bidirectional text or complex scripts).
- **One C ABI, five wrappers:** .NET, Node.js, Python, Java and Go call the same `libpdfgen_ffi`. Python and
  Go use only their standard library; the Node wrapper's one dependency is koffi.
- **Errors instead of broken PDFs:** out-of-range sizes, widths, tables and images are rejected with an error
  and never written (see [Limits](#limits)).
- **Validated output:** every test PDF goes through `qpdf --check`, the Arlington model and content-stream
  checks, and seeded random-input tests; PDFs with an added font are checked with `qpdf --check` only,
  because the vendored Arlington models do not cover CID fonts. CI runs Rust, .NET, Node.js (24 and 26),
  Python (3.10 and 3.13), Java and Go (1.24 and stable) on pushes to `main` and on pull requests.
- **Annotations and forms** (v0.7.1): highlights, underlines, strike-outs and sticky notes on a block, and fillable
  text fields, check boxes, radio buttons and drop-down lists, each with an appearance stream and no scripts, in the
  Rust core, the C ABI and all five wrappers (see [Annotations and forms](#annotations-and-forms)).
- **HTML and CSS** (v0.7.1): `Document::add_html` turns a strict, documented subset of HTML and CSS into the blocks
  above and rejects everything else by name and line. Images come only from `data:` URIs and nothing reads a file or
  the network. In the Rust core, the C ABI and all five wrappers (see [HTML and CSS](#html-and-css)).
- **Encryption** (unreleased): AES-256 (PDF 2.0, standard security handler revision 6) with a user password, an owner
  password and permission flags, in the Rust core and the C ABI; the five wrappers do not have it yet (see
  [Encryption](#encryption)).
- **GitHub releases only:** nothing is published to crates.io, NuGet, npm, PyPI or Maven. Releases tagged after v0.8.3
  carry the native library for Linux (x86_64, arm64), macOS (arm64) and Windows (x64), an SBOM and build-provenance
  attestations (see [Releasing](#releasing)). Go clients use `go get github.com/patcsy88/pdfgen/go@v0.8.3` and build
  the native library from the same tag (see [Use from Go](#use-from-go)).

### Release history

Full notes for every release are on the [Releases page](https://github.com/patcsy88/pdfgen/releases).
`git log v0.8.3..HEAD` lists what was pushed to `main` since the latest release.

| Release | Date | Key additions |
|---|---|---|
| [v0.8.3](https://github.com/patcsy88/pdfgen/releases/tag/v0.8.3) | 2026-12-11 | [SVG totals for a whole document](#svg) (new `Document::try_add_svg`; `add_html` and `pdfgen_doc_add_svg` refuse SVG past them); Node and Python no longer reach native code with a freed handle or a length their own `str` made up |
| [v0.8.2](https://github.com/patcsy88/pdfgen/releases/tag/v0.8.2) | 2026-12-10 | The PDF/A sRGB profile's copyright tag is written as `cprt`; Maven and NuGet dependency locks, checked in CI |
| [v0.8.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.8.1) | 2026-12-09 | The content limit is checked before a PNG is decoded; stricter native library loading in .NET; `SECURITY.md` and Go install steps |
| [v0.8.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.8.0) | 2026-12-08 | [Page size and margins](#page-size-and-margins); PNG images with alpha, also as `data:` images in `add_html` |
| [v0.7.2](https://github.com/patcsy88/pdfgen/releases/tag/v0.7.2) | 2026-12-05 | No API or output change: a concurrency stress test and a refreshed roadmap |
| [v0.7.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.7.1) | 2026-12-04 | [SVG](#svg), PDF/A, [PDF/UA](#pdfua), [annotations and forms](#annotations-and-forms), and the [HTML/CSS adapter](#html-and-css) |
| [v0.7.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.7.0) | 2026-12-01 | [Headers, footers and page numbers](#headers-footers-and-page-numbers); [hyperlinks and bookmarks](#hyperlinks-and-bookmarks) |
| [v0.5.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.5.0) | 2026-11-29 | Document [metadata](#metadata) |
| [v0.4.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.4.0) | 2026-11-29 | Per-document resource [limits](#limits) |
| [v0.3.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.3.0) | 2026-11-29 | Embedded TrueType fonts |
| [v0.2.2](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.2) | 2026-11-28 | A Threading section in the README; no code change |
| [v0.2.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.1) | 2026-11-28 | A table header stays with its first row; Python and Node load the default library only from the repository layout |
| [v0.2.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.2.0) | 2026-11-28 | Hardening after a review of the core, the C ABI and the wrappers: limits on pages, columns, content bytes and JPEG headers; stricter native library lookup |
| [v0.1.1](https://github.com/patcsy88/pdfgen/releases/tag/v0.1.1) | 2026-11-27 | Bug fixes and input checks (`BadDimension`, `RowTooTall`, 12-bit JPEGs refused) |
| [v0.1.0](https://github.com/patcsy88/pdfgen/releases/tag/v0.1.0) | 2026-11-27 | First tagged release |

Version 0.6.0 (headers, footers and page numbers) was never tagged: CI failed on its release commit, and its changes
are in v0.7.0.

Upgrading: v0.2.0 rejects some input that v0.1.1 rendered (see [Limits](#limits)). v0.3.0, v0.4.0, v0.5.0, v0.7.0, v0.7.1
and v0.8.0 each added variants to `Error` or `Block`, so a `match` that lists every variant needs new arms; in Java,
v0.3.0 made a literal `null` as the font argument of `addText` ambiguous.

## Prerequisites

| Tool | Needed for | Tested with |
|---|---|---|
| Rust (rustc + cargo) | everything | 1.100.0 |
| C and C++ compiler (`cc`, `c++`) | linking Rust binaries; the header test in `ffi/tests/c_header.rs` compiles C99 and C++17 | gcc and g++ 12.2 |
| `qpdf` | the tests call `qpdf --check` on every PDF they produce | 11.3.0 |
| [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) | license, advisory, ban and source checks | 0.22.1 |
| [Ghostscript](https://ghostscript.com/) (`gs`) | the SVG pixel tests rasterise PDFs; without it they print a notice and pass, and `PDFGEN_REQUIRE_GS=1` (set in CI) makes a missing `gs` a failure | 10.00.0 |
| .NET SDK 10 | the wrapper and its tests | 10.0.404 |
| Node.js | the Node wrapper and its tests (`engines` is `>=24`) | 26.13.1 locally; CI runs 24 and 26: see [Use from Node.js](#use-from-nodejs) |
| Python 3 | the Python wrapper and its tests (`requires-python` is `>=3.10`); also regenerates font data | 3.11.2 |
| JDK 25 | the Java wrapper and its tests (`maven.compiler.release` is 25) | 25.0.5.1 (Microsoft build) |
| Maven | building and testing `java/` | 3.8.7 |
| Go | the Go wrapper and its tests (`go.mod` says `go 1.24`; needs `cc` for cgo) | 1.27.4 |

Debian/Ubuntu:

```bash
sudo apt install build-essential qpdf ghostscript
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
cd java && python3 dependency-lock.py                # every jar Maven downloads against java/maven.lock; needs the network

# Go: needs the release library above, Go, a C compiler (cgo) and qpdf on PATH. Standard library only.
cd go && LD_LIBRARY_PATH=../target/release go test ./...   # writes go/test-output/*.pdf
cd .. && PDFGEN_CHECK_DIR=go/test-output cargo test -p pdfgen-core --test external_pdfs
cd go && ./license-check.sh                          # fails if any third-party module appears
python3 tools/abi-check.py                           # every wrapper declares the same C ABI as ffi/src/lib.rs
python3 tools/version-check.py                       # every manifest carries the workspace version in Cargo.toml
```

The .NET build fails with a clear message if that library is missing. NuGet
restores 13 test-only packages (MIT / Apache-2.0; listed in `dotnet/NOTICE.txt`) and checks the version and SHA-512
content hash of each against `packages.lock.json` (`dotnet/Directory.Build.props` turns the lock files on). CI restores with
`dotnet restore dotnet/ --locked-mode`, which fails on any difference; after you change a `PackageReference`, run
`dotnet restore dotnet/ --force-evaluate` and commit both lock files. To keep the NuGet cache and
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
The .NET job restores in locked mode and fails if the restore creates or changes a lock file. The Java job gives every
Maven step one local repository and checks every jar in it against `java/maven.lock`.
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

Pushing `vX.Y.Z` (the `go/vX.Y.Z` tag does not) also starts `.github/workflows/release.yml`. It runs
`tools/version-check.py --tag` again, builds `cargo build --release --locked -p ffi` on a runner of each platform, and
creates a draft GitHub release for the tag with these assets:

| Asset | Contents |
|---|---|
| `pdfgen-ffi-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz`, `pdfgen-ffi-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz`, `pdfgen-ffi-X.Y.Z-aarch64-apple-darwin.tar.gz` | One directory of the same name holding `lib/libpdfgen_ffi.so` (`.dylib` on macOS), `include/pdfgen.h`, `LICENSE-MIT`, `LICENSE-APACHE` and a `README.txt` that names the version |
| `pdfgen-ffi-X.Y.Z-x86_64-pc-windows-msvc.zip` | The same layout with `lib/pdfgen_ffi.dll` and `lib/pdfgen_ffi.dll.lib`, the import library: pass it to the MSVC linker to link the DLL from C or C++ (the DLL itself has to be on `PATH` at run time) |
| `pdfgen-X.Y.Z.cdx.json` | The SBOM, a CycloneDX 1.5 document with every crate in `Cargo.lock`: version, purl, licence and, for crates.io crates, the checksum `Cargo.lock` records. It covers all platforms at once, so an archive holds a subset; a crate that `ffi` reaches only through dev-dependencies has `"scope": "excluded"` |
| `SHA256SUMS` | The SHA-256 of every other asset |

The release is a draft: write the notes and publish it yourself. The workflow never overwrites an asset: if a release
for the tag already exists, draft or published, a re-run uploads only the assets it does not have yet. The Linux
libraries are built on Ubuntu 24.04 and may not load on an older glibc; build from the tag there.
`python3 tools/package-native.py` packages a local release build the same way, `python3 tools/sbom.py` prints the SBOM,
and `python3 -m unittest discover -s tools` runs their tests, which CI runs too.

### Verifying a download

Every asset has a build-provenance attestation that GitHub Actions signed for the release run, and every archive has
an attestation that `pdfgen-X.Y.Z.cdx.json` is its SBOM. With a recent [GitHub CLI](https://cli.github.com/), in the
directory that holds the files:

```bash
sha256sum -c SHA256SUMS      # macOS: shasum -a 256 -c SHA256SUMS; add --ignore-missing if you fetched only some files
gh attestation verify <file> --repo patcsy88/pdfgen
# Stricter: also require the release workflow and the tag it ran for.
gh attestation verify <file> --repo patcsy88/pdfgen \
  --signer-workflow patcsy88/pdfgen/.github/workflows/release.yml --source-ref refs/tags/vX.Y.Z
# The SBOM attestation of an archive.
gh attestation verify <archive> --repo patcsy88/pdfgen --predicate-type https://cyclonedx.org/bom
```

The first command shows that the files are the ones the workflow listed; the second, that GitHub Actions built the file
from this repository (a file with no matching attestation fails). It does not say the code has no vulnerabilities: see
[SECURITY.md](SECURITY.md). Releases up to v0.8.3 were made by hand and have no assets and no attestations.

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

The default page is A4 (595 x 842 pt) with 50 pt margins; see Page size and margins below. `Image::rgb` and `Image::gray`
take 8-bit pixels; `Image::jpeg` embeds a baseline or progressive gray/RGB JPEG
unchanged (CMYK is rejected). `Image::png` takes a PNG of any colour type and bit depth (Adam7 included), decodes it to
8-bit gray or RGB, and turns an alpha channel or a `tRNS` chunk into a soft mask (an image that turns out opaque has
none); gamma, colour profile and animation chunks are ignored and an unknown critical chunk is an error. A file over
100 Mpx, or one whose inflated scanline data, or whose decoded pixels and soft mask, would pass 256 MiB, is
`Error::BadPng`.

### Text and fonts

The twelve standard faces are not embedded; the viewer supplies them. They are `Helvetica`, `Helvetica-Bold`,
`Helvetica-Oblique`, `Helvetica-BoldOblique`, `Courier`, `Courier-Bold`, `Courier-Oblique`, `Courier-BoldOblique`,
`Times-Roman`, `Times-Bold`, `Times-Italic` and `Times-BoldItalic` (Symbol and ZapfDingbats are not offered). Their
text is encoded as WinAnsi, so ASCII and Latin-1 work and every other character is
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
the file far below the 10^10 bytes the xref table can address (`render` fails with `Error::TooLarge` if it still gets there: the ceiling charges page content, image data and font files, not the objects around them) and bound the work `render` and `add_font` do.

| Limit | Default and ceiling | Lowest value | Checked |
|---|---|---|---|
| Pages | 10000 | 1 | `render` |
| Content bytes: uncompressed page content, image data and the font files used, counted together | 256 MiB | 1 | `render`, `add_font` for the font files held, and `add_html` and `add_png` for the PNG images they add |
| Table columns | 256 | 1 | `render` |
| Fonts | 64 | 0 | `add_font` |
| Font file size | 16 MiB | 1 | `add_font` |

Set limits before `add_font`, `add_html` and `add_png`. Exceeding a limit makes `render`, `add_font`, `add_html` or `add_png` fail (`Error::TooLarge`
for pages and content bytes, `Error::BadDimension` for columns, `Error::BadFont` for the font limits, `Error::BadHtml` for a
PNG in an `add_html` page and `Error::BadPng` for a PNG given to `add_png`, in both cases one that would pass the content bytes left; C error code `-4`). A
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

The JPEG and PNG pixel cap (100 Mpx), the two PNG size caps (256 MiB each, for the inflated scanline data and for
the decoded pixels with their soft mask) and the document-wide SVG caps (1 000 000 elements, 10 000 000 path
segments and 2 000 000 clip-path segments in all the SVGs of one document, see [SVG](#svg)) are not configurable. A lowered `max_content_bytes` is checked when `render` runs,
and for a PNG by `add_html` and `add_png` (the C ABI's and every wrapper's add-PNG call), before the PNG is inflated, against
what the limit leaves after the image data the document already holds. It is not checked when an `Image` you decoded yourself
is added with `add_image`, or when a JPEG or raw image is added: those count at `render`.

Other input is checked whatever the limits are:

| Input | Rule | Error |
|---|---|---|
| Text size | at least 1 and at most the page's text height / 1.2 (618.33 pt on the default page), never above 1000 | `Error::BadDimension` at `render` |
| Table font size | 1 to 1000 | `Error::BadDimension` at `render` |
| Column width | finite and above 8 pt (twice the cell padding); the columns together may not reach beyond x = 32767 | `Error::BadDimension` at `render` |
| Image and SVG width | finite and positive; one wider than the text area is scaled down | `Error::BadDimension` at `render` |
| Table row | a row and the table's header must fit one page together | `Error::RowTooTall` at `render` |
| JPEG | 8-bit baseline or progressive Huffman, gray or RGB, at most 100 Mpx, one frame header whose length matches its components, an SOS marker, no truncated segment | `Error::BadJpeg` when the JPEG is added |
| Password (encryption) | at most 127 bytes of UTF-8 (a longer one is refused, not cut), no control character (NUL included) | `Error::BadEncryption` at `set_encryption`; C error code `-3` for the length, `-4` for a control character |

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
Rust `Metadata` uses `None`, and `Some("")` is rejected. A field is read back with `pdfgen_doc_get_metadata` or the
wrapper's getter (Rust: `Document::metadata()`): text comes back exactly as stored, a date as ISO 8601 with its
offset (`+00:00` reads as `Z`), and an unset field is NULL or `null`, not an error. Set metadata before `render`: it
writes what is set at that moment, and the document can be changed and rendered again.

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

### Page size and margins

A document has one page size and four margins, in points (1/72 inch), for every page. The default is A4 (595 x 842)
with 50 pt on each side, and a document that never sets the page renders to the same bytes as before. `width` and
`height` are 72 to 14400; a margin is 0 or more; the text area (the page less its margins) must stay at least 36 pt
wide and 36 pt tall. Text wraps to the text width, images and SVGs are scaled down to fit the text area, blocks start
at the left margin and stop at the bottom margin, and a text size or table row that no longer fits the text height is
rejected by `render` as before. Headers and footers use the margins for left, centre and right text but keep their
baselines 30 pt from the page edge, so a top or bottom margin under 30 pt puts them inside the text area. A note icon
is drawn 25 to 5 pt left of the text; with a left margin under 25 pt it stays on the page and covers the start of the
text. Set the page before `add_html`: tables, rules and images without a width are sized to the text width when the
HTML is added.

A rejected value is `bad dimension` (error code `-3` in the C ABI) and the old page stays. The page is read back with
`pdfgen_doc_get_page` or the wrapper's `GetPage` (Rust: `Document::page()`). Design: `docs/design/page-setup.md`.

| Where | Call |
|---|---|
| Rust | `Document::set_page(PageSetup)`: fields `width`, `height`, `margin_top`, `margin_right`, `margin_bottom`, `margin_left` (`#[non_exhaustive]`: start from `PageSetup::default()`) |
| C ABI | `pdfgen_doc_set_page(doc, width, height, margin_top, margin_right, margin_bottom, margin_left)` |
| .NET | `SetPage(width, height, marginTop, marginRight, marginBottom, marginLeft)` |
| Node.js | `setPage(width, height, marginTop, marginRight, marginBottom, marginLeft)` |
| Python | `set_page(width, height, margin_top, margin_right, margin_bottom, margin_left)` |
| Java | `setPage(width, height, marginTop, marginRight, marginBottom, marginLeft)` |
| Go | `SetPage(width, height, marginTop, marginRight, marginBottom, marginLeft float32)` |

```rust
use pdfgen_core::PageSetup;

let mut page = PageSetup::default();
page.width = 612.0; // US Letter
page.height = 792.0;
page.margin_left = 72.0;
doc.set_page(page)?;
```

### Headers, footers and page numbers

Since v0.7.0 (built as 0.6.0, which was never tagged) a page can carry up to three one-line texts (left, centre, right) in a header band and three in a footer band, drawn inside the
margin: the header baseline is 30 pt below the top edge, the footer baseline 30 pt above the bottom edge, whatever the margins. The
body text area does not change, and a document that sets no text renders as before. A text is at most 1024 bytes
of UTF-8 with no control character except TAB (drawn as a space), and may hold `{page}` (the page number),
`{pages}` (the number of the last page: first page number plus the page count minus 1), `{{` and `}}` (a literal
`{` and `}`); any other `{` or `}` is rejected. Each band has one font (a built-in face or an added font of the same
document, default Helvetica) and one size (1 to 20 pt, default 9). `render` fails if the slots of a band overlap on
some page or one is wider than the text width (495 pt on the default page). Page numbering can start above 1 (up to 1000000), and the first page can be
left without header and footer; its number still counts.

A rejected value is error code `-3` through the C ABI (`-2` for invalid UTF-8, `-1` for a NULL document) and the old
value stays; an overlap found by `render` is code `-4`. In the C ABI and the wrappers, NULL or `""` clears a slot.
The slot texts (as written, `{page}` not expanded), the band font and size, and the numbering are read back with
`pdfgen_doc_get_page_text`, `pdfgen_doc_get_page_band_style` and `pdfgen_doc_get_page_numbering` or the wrappers'
getters (Rust: `Document::header_footer()`).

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
- **Links** attach to the most recently added text, image or SVG block, which becomes clickable as a whole (there are no
  links on part of a text, in table cells, headers or footers). A URI is 1 to 2048 bytes of printable ASCII
  (percent-encode a space or a non-ASCII character) with the scheme `http`, `https` or `mailto`; `javascript:`,
  `file:` and the rest are rejected. A link to an anchor may come before or after the anchor; `render` fails if there
  is no such anchor. Nothing is drawn: a link has no colour or underline of its own, so style its block (`Document::style_last`
  in Rust, `color` and `text-decoration` in `add_html`) if it must look clickable. In PDF/UA mode a link is tagged and its annotation carries `/Contents` (see [PDF/UA](#pdfua)).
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

### SVG

Added after v0.7.0, not yet released. `Svg::parse` reads SVG text (UTF-8, at most 8 MiB) into an immutable display
list, and `Document::add_svg(svg, width_pt)` adds it as a block drawn as vector graphics, not rasterised. A block is
laid out like an image: at the left margin, `width_pt` points wide and as tall as its aspect ratio makes it, scaled
down to the text area when wider or taller, moved to a new page when it does not fit, with 8 pt below it. A link,
anchor or bookmark can point at it. A document without an SVG renders byte for byte as before.

**Strict by design.** The accepted subset is below. Anything outside it is not ignored: parsing fails with
`Error::BadSvg` and a message that names the feature and the line (`line 7: <pattern> unsupported element`),
so a picture is never silently wrong. The one value that is ignored without an error is a `font-style` other than
`normal`, `italic` or `oblique`.

| Area | Accepted |
|---|---|
| Elements | `svg` (the root only), `g`, `defs`, `use`, `rect` (with `rx`, `ry`), `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`, `text`, `clipPath`, `linearGradient`, `radialGradient`, `stop` |
| `use` | `href="#id"` (or `xlink:href`) to a `g` or a drawable element, with `x` and `y`; the target may be in `defs`. A reference to anything else, a cycle, or an expansion deeper than 32 levels is an error |
| Lengths | A number, or a number with `px`, `pt`, `pc`, `mm`, `cm` or `in`. On the root `width` and `height` 1 px is 0.75 pt; elsewhere a length is in user units (1 px is 1 user unit). `%`, `em` and `ex` are errors |
| Viewport | `viewBox`, `width`, `height` and `preserveAspectRatio` (`none`, or any alignment with `meet` or `slice`; the default is `xMidYMid meet`) on the root, which needs a `viewBox` or both a `width` and a `height`. The box is clipped, as SVG's root has `overflow: hidden` |
| Presentation | `fill`, `stroke`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `fill-rule`, `fill-opacity`, `stroke-opacity`, `opacity`, `color`, `display` (`none`, `inline`, `block`), `font-family`, `font-size`, `font-weight`, `text-anchor`, as attributes or in `style="a:b;c:d"`. A `style` declaration beats an attribute; all but `opacity` and `display` inherit, through `g` and `use` |
| Colour | `#rgb`, `#rrggbb`, `rgb(r, g, b)` with integers or percentages, the 147 SVG colour keywords, `none`, `currentColor`. All colour is `DeviceRGB`. `fill` and `stroke` may be `url(#id)` naming a gradient (see Gradients); any other `url(...)` and `transparent` are errors |
| `transform` | `matrix`, `translate`, `scale`, `rotate(a [cx cy])`, `skewX`, `skewY`, in a list. An element whose transform is singular is not drawn, as in SVG |
| Path data | Every command `M m L l H h V v C c S s Q q T t A a Z z`, implicit repeats, separators left out (`a1 1 0 00.5.5`). Arcs become Bézier curves of at most 90 degrees. An error in the data is an error, not "draw up to it" |
| Text | One `text` element with character data (white space as in a browser, or kept with `xml:space="preserve"`), `x`, `y`, `font-size`, `font-family`, `font-weight`, `font-style`, `text-anchor`, `fill`. `font-family` is mapped by its first known name: `monospace`, `courier` and `courier new` to Courier, `helvetica`, `arial` and `sans-serif` to Helvetica, `serif`, `times`, `times new roman` and `georgia` to Times, otherwise Helvetica; a `font-weight` of `bold` or 600 and up selects the bold face, and a `font-style` of `italic` or `oblique` the slanted face (Oblique for Helvetica and Courier, Italic for Times). A character outside WinAnsi is written as `?`, as in body text. A stroked text is an error (put `stroke="none"` on it) |
| Opacity | `fill-opacity` and `stroke-opacity` on anything; `opacity` below 1 on a shape that paints only a fill or only a stroke (it multiplies the matching one) |
| Clipping | `clipPath` (with or without `clipPathUnits="userSpaceOnUse"`) holding one `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon` or `path` (its own `transform` and `clip-rule`, `nonzero` by default, apply), and `clip-path="none"` or `clip-path="url(#id)"` on any shape, `g`, `use` or `text`. A clip is read in the user space of the clipped element, its `transform` included (and a `use`'s `x` and `y`), and clips on nested elements intersect. A `clipPath` with no area (no shape, a zero size, `display="none"`, a singular transform) hides what it clips. A `clipPath` with two shapes (a union), with `text` or `use`, with `objectBoundingBox` units, or with a `clip-path` of its own is an error; so is `clip-rule` anywhere else |
| Gradients | `linearGradient` and `radialGradient`, with `stop` children, as `fill` or `stroke` (`url(#id)`), drawn as PDF shading patterns. Linear: `x1`, `y1`, `x2`, `y2` (default `0%`, `0%`, `100%`, `0%`); radial: `cx`, `cy`, `r` (default `50%`) and `fx`, `fy` (default the centre, and inside the circle); both: `gradientUnits` (`objectBoundingBox`, the default, where a coordinate is a fraction or a percentage of the shape's box, or `userSpaceOnUse`, where a percentage is an error), `gradientTransform`, `spreadMethod="pad"`. A `stop` has `offset` (a number or a percentage, clamped and kept in order), `stop-color` (a colour, black by default) and `stop-opacity` of 1; equal offsets make a hard edge. As SVG says: no stops paints nothing; one stop, coinciding end points or `r="0"` paint the last stop's colour; a bounding-box gradient on a shape with no width or height, or a `gradientTransform` that cannot be inverted, paints nothing. An error: `spreadMethod` other than `pad`, `href` on a gradient, `fr`, a focal point outside the circle, `stop-opacity` below 1, `currentColor` as a `stop-color`, more than 256 stops, a gradient on `text`, a fallback colour after `url(#id)` |
| Ignored | `class`, `data-*`, `aria-*`, `role`, `focusable`, `version`, `baseProfile`, `shape-rendering`, `text-rendering`; the properties `mask`, `filter`, `marker*`, `vector-effect`, `visibility`, `overflow`, `paint-order`, `text-decoration`, `letter-spacing` and `word-spacing` when set to their default (`none`, `visible`, `hidden`, `normal`); comments, processing instructions, `title`, `desc`, `metadata` and any element or attribute of another namespace (`inkscape:`, `sodipodi:`) |

**Rejected, by name:** `style`, `image`, `filter`, `mask`, `pattern`, `marker`,
`symbol`, `switch`, `foreignObject`, `script`, `a`, `tspan`, `textPath`, `animate*`, `set`, a nested `svg`, any other
element, any other attribute (`onclick`, `pathLength`, ...), a property value outside the table (`fill="url(x.svg#g)"`,
`stroke-width="2em"`, `stroke-width="-1"`, `stroke-miterlimit="0.5"`), `opacity` below 1 on a group, on a `use`, or on a
shape that is both filled and stroked (it needs a transparency group), a `<!DOCTYPE`, an entity other than the five
predefined ones and numeric references, UTF-16 or another `encoding`, a duplicate attribute or `id`, and every
`href` that is not `#id` on a `use` (an SVG can never make pdfgen read a file or open a connection). The message of
each carries the line and the name.

**Geometry.** The block is `width_pt` wide and `width_pt * H / W` high, where `W` and `H` are the root `width` and
`height` in points (or the `viewBox` size when they are absent; a `viewBox` alone gives only an aspect ratio). A side
that rounds to zero fails `render` with `Error::BadDimension`, as for an image. Every number written to the page must
be finite and at most 32767 in magnitude, so `render` rejects a coordinate, transform, stroke width, dash or text
position beyond it (`BadSvg`, naming the element), and also a `viewBox` so small that mapping it into the box needs
a number beyond it. Numbers are written with at most 4 decimals, so a `viewBox` much smaller than 1 unit loses
precision: scale the file's coordinates up.

**Output.** Each element is written as a `q ... Q` group in the page's content stream, with its resolved colours,
line state (only what differs from the PDF defaults; the miter limit is written because SVG's default is 4 and PDF's
is 10), path, and a paint operator; a shape that paints nothing writes nothing. The y axis is flipped once, in the
first `cm` of the block, so paths are written in SVG user coordinates; text is written with a flipped text matrix so it
is upright. Opacity uses an `ExtGState` (`/ca`, `/CA`) per distinct pair of fill and stroke opacity, named `/GS1`,
`/GS2`, ... in order of first use and numbered after the outline items (no other object id moves); a page lists only
those it uses, and a document may use at most 256 pairs (`Error::TooLarge`). A shape that is both filled and stroked and
translucent is written as a fill and then a stroke, which is what SVG paints (a PDF `B` operator composites the two as
one object). Everything is appended through the page-content cap, element by element, so
`max_content_bytes` holds and `TooLarge` is the failure.

**Limits**, fixed constants checked while the document is built, so a hostile file fails quickly and before it
allocates much (`MAX_SVG_BYTES`, `MAX_SVG_DEPTH`, `MAX_SVG_ELEMENTS`, `MAX_SVG_SEGMENTS`, and the text budget
`MAX_SVG_TEXT_BYTES`), and, for all the SVGs of one document together, `MAX_DOCUMENT_SVG_ELEMENTS`,
`MAX_DOCUMENT_SVG_SEGMENTS` and `MAX_DOCUMENT_SVG_CLIP_SEGMENTS`:

| Limit | Value |
|---|---|
| Input | 8 MiB |
| Element nesting, `use` expansion included | 32 |
| Elements, after `use` expansion | 100 000 |
| Path segments (arcs split), after `use` expansion | 1 000 000 |
| Elements in all the SVGs of one document, counted the same way | 1 000 000 |
| Path segments in all the SVGs of one document, counted the same way | 10 000 000 |
| Clip-path segments in all the SVGs of one document, after `use` expansion | 2 000 000 |
| Text drawn, after `use` expansion | 1 MiB |
| `stroke-dasharray` | 32 numbers, none negative, a sum above 0, and not all below 0.00005 |
| `transform` list | 64 transforms |

Each element's attributes are parsed once, so a `use` of a huge `d` or `style` many times costs the document's size, not
its size times the uses; a `use` chain that would expand to 10^9 shapes fails at the element limit.

The limits of one SVG do not bound a document of many: a parsed SVG is held as every element it expands to, so an SVG
of under 1 KB that stays inside them holds about 7.5 MiB (32 768 shapes at about 240 bytes each), and a page of them,
from a few tens of KB of HTML, held hundreds of MiB before `render` applied `max_content_bytes`. A clip is held again
for every element it clips, at 56 bytes a segment, where the uses of a path share one copy, so the clip segments have
a total of their own. The three document-wide totals stop that when an SVG is added: `add_html` (an inline `<svg>`,
a `data:image/svg+xml` image and each `<hr>`, which is a two-element SVG), `Document::try_add_svg` and
`pdfgen_doc_add_svg`, which every wrapper calls, refuse an SVG that would take the document's SVGs past any one of
them, with `Error::BadSvg` (`Error::BadHtml` with the line from `add_html`; C error code `-4`), and the document is
unchanged. They count each block, so one `Svg` added twice counts twice. A document of 100 000-element SVGs takes
ten. What a document holds at the totals is bounded, not small: an element costs about 240 bytes (336 with a gradient
fill and a gradient stroke), a clip segment and a path segment 56 bytes each, and the uses of a path do not repeat its
segments. That is up to about 320 MiB of elements, 107 MiB of clips and, for 10 000 000 path segments (some 40 MB of
SVG text), 534 MiB of path data: about 1 GiB at most, an estimate from those sizes, and the largest parts compete for
the same segments. `Document::add_svg` does not check them, as `add_image` does not check an image: you hold that `Svg`
already, though it counts for what is added after it.

| Where | Parse and add |
|---|---|
| Rust | `Svg::parse(&[u8])` then `try_add_svg(svg, width_pt)`, which also checks the document-wide totals (or `add_svg(svg, width_pt)` or `add(Block::Svg { svg, width })`, which do not); `Svg::width()` and `height()` are the root viewport in points; `Svg` is `Clone` and a clone shares the display list |
| C ABI | `pdfgen_doc_add_svg(doc, data, len, width_pt)`: UTF-8 text, not NUL-terminated; parsed at the call. `NULL` doc, or `NULL` data with `len` above 0, is `-1`; a `width_pt` that is not finite and above 0 is `-3`; a rejected SVG, or one that would pass the document-wide totals, is `-4` with the message in `pdfgen_last_error()`, and the document is unchanged |
| .NET | `AddSvg(byte[], float)`, `AddSvg(string, float)` |
| Node.js | `addSvg(svg, widthPt)` for a `string`, `Buffer` or `Uint8Array` |
| Python | `add_svg(svg, width_pt)` for `str`, `bytes`, `bytearray` or `memoryview` |
| Java | `addSvg(byte[], float)`, `addSvg(String, float)` |
| Go | `AddSvg([]byte, float32) error`, `AddSvgString(string, float32) error` |

```rust
use pdfgen_core::{Document, Svg};

let svg = Svg::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#eef"/>
  <circle cx="60" cy="50" r="30" fill="steelblue" fill-opacity="0.6"/>
  <path d="M110 80 L140 20 L170 80 Z" fill="none" stroke="crimson" stroke-width="4" stroke-linejoin="round"/>
  <text x="100" y="95" font-size="10" text-anchor="middle">A chart</text>
</svg>"##)?;
let mut doc = Document::new();
doc.add_svg(svg, 300.0);
```

Not supported, on purpose: patterns, masks, filters, markers, `image`, `symbol`, nested `svg`, `style`
sheets and CSS selectors, `tspan` and `textPath`, text in an added font, bidirectional or shaped text, group
opacity, CMYK or ICC colour, gradients that inherit from another gradient (`href`), `reflect` and `repeat` spreads, and an SVG with text in PDF/A or PDF/UA mode (both refuse it; in PDF/UA mode an SVG
without text is a figure, see [PDF/UA](#pdfua)). The design notes are `docs/design/svg.md` and `docs/design/svg-gradients.md`.

### PDF/UA

Added in v0.7.1. `set_pdfua` makes `render` write a tagged PDF/UA-2 file (ISO 14289-2:2024, the part defined
on PDF 2.0), or fail with an error that names the block that cannot conform. Without it nothing changes: a document that
does not call `set_pdfua` renders byte for byte as before, with no structure tree and no marked content (design:
`docs/design/pdfua.md`). PDF/UA-1 is not offered.

| Where | Level | Roles of the last block |
|---|---|---|
| Rust | `set_pdfua(Some(PdfuaLevel::Ua2))`, `set_pdfua(None)` | `heading_last(level)`, `alt_last(text)`, `artifact_last()` |
| C ABI | `pdfgen_doc_set_pdfua(doc, level)`; `PDFGEN_PDFUA_OFF` (0), `PDFGEN_PDFUA_2` (2) | `pdfgen_doc_heading_last(doc, level)`, `pdfgen_doc_alt_last(doc, text)`, `pdfgen_doc_artifact_last(doc)` |
| .NET | `SetPdfUa(PdfUaLevel)`; `PdfUaLevel.Off`, `PdfUaLevel.Ua2` | `HeadingLast(int)`, `AltLast(string)`, `ArtifactLast()` |
| Node.js | `setPdfUa(level)`; `PdfUaLevel.Off`, `PdfUaLevel.Ua2` | `headingLast(level)`, `altLast(text)`, `artifactLast()` |
| Python | `set_pdfua(level)`; `PdfUaLevel.OFF`, `PdfUaLevel.UA2` | `heading_last(level)`, `alt_last(text)`, `artifact_last()` |
| Java | `setPdfUa(PdfUaLevel)`; `PdfUaLevel.OFF`, `PdfUaLevel.UA2` | `headingLast(int)`, `altLast(String)`, `artifactLast()` |
| Go | `SetPdfUa(PdfUaLevel)`; `PdfUaOff`, `PdfUa2` | `HeadingLast(int)`, `AltLast(string)`, `ArtifactLast()` |

- **Roles** attach to the most recently added block, like `link_last`. `heading_last` makes a text block a heading of
  level 1 to 6 (the default is a paragraph). `alt_last` gives an image or SVG alternative text: 1 to 1024 bytes, not
  blank, no control character except TAB, LF and CR. `artifact_last` marks an image, SVG or text block decorative, so
  assistive technology skips it (a decorative block cannot be a link). A block takes one role. A bad level or text,
  no block, a block of the wrong kind or a block that already has a role is an error at once (Rust `Error::BadPdfUa`,
  C ABI code `-3`) and leaves the document unchanged. On a field a role call is refused even while PDF/UA is off; elsewhere the role calls are accepted and ignored while it is off, so
  one code path can build both kinds of file.
- **What `render` checks**, before any layout, and fails (Rust `Error::BadPdfUa`, code `-4` through the C ABI and the
  wrappers, the message names the block by its zero-based position and kind) for:
  - text, a table, or a header or footer band with text in a built-in face, and an SVG with text (drawn in a built-in
    face). PDF/UA requires embedded fonts and pdfgen embeds only an added TrueType font: use `add_font`, set the text
    in it, use `add_table_with_font`, and set the band font. No built-in font is written in PDF/UA mode;
  - a missing title or language in the metadata (`Metadata::title`, `Metadata::language`);
  - an image or SVG with neither `alt_last` nor `artifact_last`;
  - a heading level that skips (H1 then H3; the first heading must be H1) and a heading with no text;
  - a link on a block with no text or alternative text, such as an image link without `alt_last`;
  - during layout, a character the added font has no glyph for.
- **What it writes:** `/MarkInfo`, a `/StructTreeRoot` with one `Document` element holding `H1` to `H6`, `P`,
  `Table` (`TR`, `TH` with a column scope, `TD`), `Figure` (with `/Alt`) and `Link` elements in block order, a parent
  tree, `/StructParents` and `/Tabs /S` on every page, `ViewerPreferences` with `DisplayDocTitle`, the catalog `/Lang`
  and the PDF/UA identification (`pdfuaid:part` 2, `pdfuaid:rev` 2024) in the XMP stream, which is written even
  without other metadata. Text is marked content with a marked-content id; headers and footers, table shading and
  borders, a repeated table header row and the SVG viewport clip are artifacts. A link annotation gets `/Contents`
  (the text of its block, cut at 256 bytes, or its alternative text), `/StructParent` and the Print flag. Bookmarks and
  links to an anchor are GoTo actions with a page destination and a structure destination. Tags count against `max_content_bytes`.
- **With PDF/A:** call `set_pdfa` as well. Both identifications go in one XMP packet and one file is PDF/A-4 and
  PDF/UA-2. Either one alone is fine; PDF/UA mode does not turn PDF/A on.

```rust
use pdfgen_core::{Document, Metadata, PdfuaLevel, Svg};

let mut doc = Document::new();
let font = doc.add_font(std::fs::read("DejaVuSans.ttf")?)?;
doc.set_metadata(Metadata { title: Some("Report".into()), language: Some("en".into()), ..Default::default() })?;
doc.set_pdfua(Some(PdfuaLevel::Ua2));
doc.add_text("Report", font, 20.0);
doc.heading_last(1)?;
doc.add_svg(Svg::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><circle cx="20" cy="20" r="18"/></svg>"##)?, 80.0);
doc.alt_last("A circle")?;
let pdf = doc.render()?; // Err(Error::BadPdfUa(..)) naming the block if it cannot conform
```

What this does not promise. The checks are for the presence of structure, not its quality: pdfgen cannot tell
whether a heading is a heading, whether alternative text describes the image, or whether the reading order, which is
block order, makes sense, and it does not check colour contrast or font size. There is one language for the whole
document, no lists, captions, footnotes or other structure types beyond those above, and no tagging of an existing
PDF. The output was run against the veraPDF 1.30.4 `ua2` profile (PDF/UA-2 and Tagged PDF), and the test corpus, also
together with PDF/A-4 in one packet, passes it with zero failed rules; CI installs veraPDF and requires that run
(`PDFGEN_REQUIRE_VERAPDF=1`), and a local run without veraPDF skips it. That is one validator's reading of the standard,
not a certificate: no screen reader or other validator was used.

### Annotations and forms

Added in v0.7.1. A text block can carry a highlight, an underline or a strike-out, a text, image or SVG
block can carry a sticky note, and a document can hold a fillable form: text fields, check boxes, radio buttons,
drop-down lists, list boxes, push buttons and unsigned signature fields, each a block in the flow. Every annotation
and field has an appearance stream, so the file looks right in any viewer. The only actions written are those of a
push button (submit the form to an `http` or `https` address, reset it, or open a link); no JavaScript, calculation or
`/AA` is ever written, and nothing here can make a script action. The viewer fills the form and the user saves the
file. A document with neither annotations nor fields renders byte for byte as before (design:
`docs/design/annotations-forms.md`). The list box, push button and signature field are not in a release yet (the last
is v0.8.3).

| Where | Annotate the last block | Text field | Check box | Radio button | Drop-down |
|---|---|---|---|---|---|
| Rust | `annotate_last(AnnotKind, &str)`; `AnnotKind::{Highlight, Underline, StrikeOut, Note}` | `add_field(Field)` with `FieldKind::Text { value, multiline }` | `FieldKind::Checkbox { checked }` | `FieldKind::Radio { group, export, selected }` | `FieldKind::Dropdown { options, selected }` |
| C ABI | `pdfgen_doc_annotate_last(doc, kind, contents)`; `PDFGEN_ANNOT_HIGHLIGHT` (0), `_UNDERLINE` (1), `_STRIKEOUT` (2), `_NOTE` (3) | `pdfgen_doc_add_text_field(doc, name, value, width_pt, height_pt, flags, tooltip)` | `pdfgen_doc_add_checkbox(doc, name, checked, size_pt, flags, tooltip)` | `pdfgen_doc_add_radio(doc, group, export_value, selected, size_pt, flags, tooltip)` | `pdfgen_doc_add_dropdown(doc, name, options, n, selected, width_pt, height_pt, flags, tooltip)` |
| .NET | `AnnotateLast(PdfAnnotKind, string)`; `PdfAnnotKind.Highlight`, `Underline`, `StrikeOut`, `Note` | `AddTextField(name, value, width, height, PdfFieldOptions?)` | `AddCheckbox(name, isChecked, size, PdfFieldOptions?)` | `AddRadio(group, exportValue, selected, size, PdfFieldOptions?)` | `AddDropdown(name, IReadOnlyList<string> choices, int? selected, width, height, PdfFieldOptions?)` |
| Node.js | `annotateLast(kind, contents)`; `AnnotKind.Highlight`, `Underline`, `StrikeOut`, `Note` | `addTextField(name, { value, width, height, required, readOnly, multiline, tooltip })` | `addCheckbox(name, { checked, size, required, readOnly, tooltip })` | `addRadio(group, exportValue, { selected, size, required, readOnly, tooltip })` | `addDropdown(name, choices, { selected, width, height, required, readOnly, tooltip })` |
| Python | `annotate_last(kind, contents)`; `AnnotKind.HIGHLIGHT`, `UNDERLINE`, `STRIKEOUT`, `NOTE` | `add_text_field(name, value=None, *, width, height, required, read_only, multiline, tooltip)` | `add_checkbox(name, *, checked, size, required, read_only, tooltip)` | `add_radio(group, export_value, *, selected, size, required, read_only, tooltip)` | `add_dropdown(name, options, *, selected, width, height, required, read_only, tooltip)` |
| Java | `annotateLast(PdfAnnotKind, String)`; `PdfAnnotKind.HIGHLIGHT`, `UNDERLINE`, `STRIKEOUT`, `NOTE` | `addTextField(name, value)`, `addTextField(name, value, width, height, FieldOptions)` | `addCheckbox(name, checked)`, `addCheckbox(name, checked, size, FieldOptions)` | `addRadio(group, exportValue, selected)`, `addRadio(group, exportValue, selected, size, FieldOptions)` | `addDropdown(name, List<String> choices, int selected)`, `addDropdown(name, choices, selected, width, height, FieldOptions)` |
| Go | `AnnotateLast(AnnotKind, string) error`; `AnnotHighlight`, `AnnotUnderline`, `AnnotStrikeOut`, `AnnotNote` | `AddTextField(name, value string, width, height float32, FieldOptions) error` | `AddCheckbox(name string, checked bool, size float32, FieldOptions) error` | `AddRadio(group, exportValue string, selected bool, size float32, FieldOptions) error` | `AddDropdown(name string, choices []string, selected int, width, height float32, FieldOptions) error` |

The list box, push button and signature field:

| Where | List box | Push button | Signature field |
|---|---|---|---|
| Rust | `FieldKind::ListBox { options, selected: Vec<usize>, multi_select }` | `FieldKind::PushButton { caption, action }`; `ButtonAction::{None, Submit { url }, Reset, Uri { uri }}` | `FieldKind::Signature` |
| C ABI | `pdfgen_doc_add_listbox(doc, name, options, n, selected, n_selected, width_pt, height_pt, flags, tooltip)` | `pdfgen_doc_add_push_button(doc, name, caption, action, target, width_pt, height_pt, flags, tooltip)`; `PDFGEN_BUTTON_NONE` (0), `_SUBMIT` (1), `_RESET` (2), `_URI` (3) | `pdfgen_doc_add_signature_field(doc, name, width_pt, height_pt, flags, tooltip)` |
| .NET | `AddListbox(name, IReadOnlyList<string> choices, IReadOnlyList<int>? selected, width, height, PdfFieldOptions?)` | `AddPushButton(name, caption, PdfButtonAction action, string? target, width, height, PdfFieldOptions?)`; `PdfButtonAction.None`, `Submit`, `Reset`, `Uri` | `AddSignatureField(name, width, height, PdfFieldOptions?)` |
| Node.js | `addListBox(name, choices, { selected, multiSelect, width, height, required, readOnly, tooltip })` | `addPushButton(name, caption, action, target, { width, height, required, readOnly, tooltip })`; `ButtonAction.None`, `Submit`, `Reset`, `Uri` | `addSignatureField(name, { width, height, required, readOnly, tooltip })` |
| Python | `add_listbox(name, options, *, selected=(), width, height, required, read_only, multi_select, tooltip)` | `add_push_button(name, caption, action=ButtonAction.NONE, target=None, *, width, height, required, read_only, tooltip)`; `ButtonAction.NONE`, `SUBMIT`, `RESET`, `URI` | `add_signature_field(name, *, width, height, required, read_only, tooltip)` |
| Java | `addListbox(name, List<String> choices, List<Integer> selected)`, `addListbox(name, choices, selected, width, height, FieldOptions)` | `addPushButton(name, caption, ButtonAction action, String target)`, `addPushButton(name, caption, action, target, width, height, FieldOptions)`; `ButtonAction.NONE`, `SUBMIT`, `RESET`, `URI` | `addSignatureField(name)`, `addSignatureField(name, width, height, FieldOptions)` |
| Go | `AddListbox(name string, choices []string, selected []int, width, height float32, FieldOptions) error` | `AddPushButton(name, caption string, action ButtonAction, target *string, width, height float32, FieldOptions) error`; `ButtonNone`, `ButtonSubmit`, `ButtonReset`, `ButtonURI` | `AddSignatureField(name string, width, height float32, FieldOptions) error` |

The field options are the flags `required`, `read_only`, `multiline` and `multi_select` and the tooltip:
`PDFGEN_FIELD_FLAG_REQUIRED` (1), `PDFGEN_FIELD_FLAG_READONLY` (2), `PDFGEN_FIELD_FLAG_MULTILINE` (4) and
`PDFGEN_FIELD_FLAG_MULTISELECT` (8) in the C ABI, the `Field` struct in Rust, a `PdfFieldOptions` record (`Required`,
`ReadOnly`, `Multiline`, `MultiSelect`, `Tooltip`) in .NET, a `FieldOptions` object in Go (the same five names) and a
chainable `FieldOptions.none().required().readOnly().multiline().multiSelect().tooltip(text)` in Java; Node.js and
Python take them as options and keyword arguments. `multiline` is for text fields only and `multi_select` for list
boxes only (through the C ABI any other field with either set is error code `-3`, as is `multiline` on a list box). The
defaults, where a wrapper has them, are 200 by
20 pt for a text field and a drop-down, 200 by 80 pt for a list box, 120 by 24 pt for a push button, 200 by 50 pt for a
signature field, and a 14 pt square for a check box and a radio button. A drop-down's `selected` is an index, or none
(`-1` in C, Go and Java, `None` in Python and .NET, left out in Node.js); another negative value is `-3`. A list box's
`selected` is a list of indexes (empty for none; in C, a pointer and a count, with NULL allowed only for a count of 0);
a negative index is `-3`.

A push button's `target` must be absent (NULL, `null`, `None`) for the actions `None` and `Reset`, which is `-3`
otherwise, and present for `Submit` and `Uri`: through the C ABI a NULL target there is error code `-1`, not `-3`, and
the wrappers pass that on.

- **Annotations** attach to the most recently added block, like `link_last`, and may be combined with a link. `contents`
  is 1 to 4096 bytes (`MAX_ANNOT_CONTENTS_BYTES`), not blank, with no control character except TAB, LF and CR. A
  highlight, an underline and a strike-out need a text block that has some text (in a built-in or an added font);
  they are written as one annotation per page the block spans, with a quad per line. A note needs a text, image or SVG
  block. A block takes at most one annotation of each kind (`MAX_ANNOTS_PER_BLOCK` is 8, which the four kinds cannot
  reach). Anything else (no block, a table, a field, a repeated kind, bad contents) is `Error::BadAnnotation`,
  error code `-3` through the C ABI and the wrappers, and leaves the document unchanged.
- **Fixed look.** A highlight is yellow, drawn with the `Multiply` blend mode so the text stays readable; an underline
  and a strike-out are red 1 pt lines at the baseline and at mid-height of each line; a note is a yellow 20 by 20 pt
  icon in the left margin (from 25 to 5 pt left of the text area), level with the top of the block. There is no choice
  of colour or font. Annotations carry the Print flag and `/Contents`, and no date.
- **Fields are blocks:** laid out like an image, at the left margin, on a new page when they do not fit, with 8 pt below.
  A field is never scaled: a size outside its range is an error. A field cannot be a link, be annotated or take a
  role (`link_last`, `annotate_last` and the PDF/UA role calls refuse it); an anchor or bookmark added before
  it names its top.
- **What `render` refuses with `Error::BadField`** (message names the block and the field; found before any layout; error
  code `-4` through the C ABI and the wrappers):
  - a name that is not 1 to 128 bytes (`MAX_FIELD_NAME_BYTES`) of printable ASCII (0x20 to 0x7E) without `.`, is blank,
    or is used by another field or radio group;
  - a width or height outside 8 to 495 pt by 8 to 700 pt (text field and drop-down), or a check box or radio button
    that is not a square of 8 to 100 pt (the C ABI has one `size_pt`);
  - a tooltip that is not 1 to 256 bytes (`MAX_TOOLTIP_BYTES`) or holds a control character other than TAB, LF and CR;
  - a text value over 64 KiB (`MAX_FIELD_VALUE_BYTES`), with a control character other than TAB, LF and CR, or, in a
    single-line field, with LF or CR;
  - a drop-down with no option or more than 256 (`MAX_DROPDOWN_OPTIONS`), an option that is not 1 to 256 bytes
    (`MAX_OPTION_BYTES`), holds a control character or repeats an earlier one, or a `selected` past the last option;
  - a radio button whose group (the field name) breaks the name rules, whose own name is neither empty nor the group, an
    export value that is not 1 to 64 printable ASCII bytes (`MAX_FIELD_EXPORT_BYTES`), holds `/`, is `Off`, or repeats
    in the group; a group of more than 64 buttons (`MAX_RADIO_BUTTONS`), with two selected buttons, or whose buttons
    disagree on `required` or `read_only`.
  - a list box: the options follow the drop-down rules; `selected` holds an index past the last option, an index twice,
    or, without `multi_select`, more than one index;
  - a push button whose caption is not 1 to 128 bytes (`MAX_CAPTION_BYTES`), holds a control character or is blank, or
    whose action address is not a valid link address (1 to 2048 printable ASCII bytes, with a scheme) or, for a
    submit, whose scheme is not `http` or `https`; a URI action takes the schemes of a link (`http`, `https`, `mailto`).
  The width and height rule above (8 to 495 pt by 8 to 700 pt) holds for every field but a check box and a radio
  button. Through the C ABI a size that is not finite and above 0, a flag other than the four, `multiline` outside a
  text field, `multi_select` outside a list box, and a push button's unknown action or misplaced target are found at
  once (`-3`, or `-1` for a missing target), and the document is unchanged.
- **What it writes.** The catalog gets an `/AcroForm` with `/Fields`, `/DA` and `/DR` (Helvetica as `/Helv`, no
  added font object; no `NeedAppearances`). A text field, check box and drop-down is one widget that is also the field;
  a radio group is a parent field (value the selected export value, or `/Off`) with a widget per button. Widgets are in
  the page's `/Annots` beside links, carry the Print flag, and have `/TU` and `/Contents` when there is a tooltip. A
  value is stored in full as a PDF text string (`/V`; an empty text value writes none).
  A list box is a choice field (`/FT /Ch`, no combo flag; the multi-select flag when `multi_select`) with `/Opt`, the
  chosen options as `/V` and their indexes as `/I`. A push button is a `/FT /Btn` push-button widget whose `/A` is a
  `SubmitForm` (the address as a URL file specification, HTML form encoding), a `ResetForm` or a `URI` action, or no
  action. A signature field is `/FT /Sig` with an appearance and no value; the document has no `/SigFlags`, so a
  viewer or an external signing tool (Acrobat, pyHanko, LibreOffice) can sign it. The library never signs.
- **Appearance streams are Helvetica only, at a fixed style:** a 1 pt black border and a white background; text of at
  most 12 pt (the height less 4 pt, if smaller); a multi-line value is wrapped like text and clipped to the box; a
  check mark, radio dot and drop-down arrow are drawn as paths. A character outside WinAnsi, in a text value or a
  drop-down option, is drawn as `?` in the appearance; the stored value is unchanged and shows correctly once a viewer
  regenerates the field. A list box shows as many options from the first as its height fits (12 pt type, 14 pt rows),
  the chosen ones highlighted; a push button shows its caption (Helvetica, a character outside WinAnsi is drawn as
  `?`) centred in a grey bevelled box; a signature field is an empty box with a dashed grey outline and no text. There
  is no choice of colour or font.
- **PDF/A:** every field is refused (`Error::BadPdfa`, naming the block): the Helvetica of the appearance cannot be
  embedded. Markup and note annotations are allowed and validate as PDF/A-4.
- **PDF/UA:** a text field, a drop-down, a list box and a push button are refused (`Error::BadPdfUa`) for the same
  reason (their text is drawn in the unembedded Helvetica); a check box, a radio button and a signature field are
  allowed and need a tooltip, and a field with a bad rule reports `BadField` first. Each widget (each radio
  button) is a `Form` structure element and each annotation an `Annot` element, in reading order after its block,
  holding an object reference; the annotation `/Contents` and the tooltip give the text. With both modes set, PDF/A
  names the field first.
- **The content cap.** Annotations and fields count against `max_content_bytes` (and fail with `TooLarge`): an
  annotation 640 bytes and its `/Contents` as written for each page it appears on, and 192 for each quad; a field 256
  bytes, its strings as written, and 192 bytes plus the content for each appearance stream; a list box adds 64 bytes,
  three times each option as written and 12 bytes per selected index, and a push button 192 bytes, twice its caption as
  written and, with an address, 64 bytes and twice the address as written. In PDF/UA mode each one adds 128 bytes and
  an object reference.

```rust
use pdfgen_core::{AnnotKind, Document, Field, FieldKind, Font};

let mut doc = Document::new();
doc.add_text("Please check the dates below.", Font::Helvetica, 12.0);
doc.annotate_last(AnnotKind::Highlight, "Confirm with finance")?;
doc.add_text("Name", Font::Helvetica, 10.0);
doc.add_field(Field {
    name: "name".into(),
    kind: FieldKind::Text { value: String::new(), multiline: false },
    width: 200.0,
    height: 20.0,
    tooltip: Some("Your name".into()),
    required: true,
    read_only: false,
});
```

Not supported, on purpose: scripts and every action but a push button's submit, reset and URI, signing (a signature
field is an empty placeholder: the library writes no signature, no `/SigFlags` and no certificate), password, comb and
rich-text fields, file-select fields, free-text, ink, shape, stamp and attachment annotations, replies, annotations on
tables or SVG, fields side by side or beside text (a label is a text block above the field), and a choice of field or
annotation colours and fonts.

### HTML and CSS

Added in v0.7.1. `Document::add_html` turns a **strict, documented subset** of HTML and CSS into the blocks
the document already lays out. It is a front end, not a browser and not a second layout engine (design:
`docs/design/html-css.md`). pdfgen has one flow (text blocks at the left margin, tables, images, SVG, form fields and
page breaks), one font per text block, no inline runs and no horizontal layout; a text block as a whole can be
coloured, aligned, underlined or struck through, letter-spaced and given a line height. Whatever a page asks for that pdfgen
cannot draw is an error that names the element, attribute, property or value and its line: it is never ignored and
never a silently wrong page. The tests compare the PDF of each element with the PDF of the hand-written calls byte
for byte, and a document that never calls `add_html` renders byte for byte as before.

The same two calls, `add_html` and `name_font`, are in the C ABI (`pdfgen_doc_add_html`, `pdfgen_doc_name_font`) and in
all five wrappers; their usage is below the Rust example.

**Real-world HTML fails here, on purpose.** These are the usual causes:

- Every element that is not void has its end tag (`</p>`, `</li>`, `</td>` and `</tr>` too), elements nest properly,
  and attribute values are quoted. This is a strict tokenizer, not the HTML5 parsing algorithm, so implied end tags
  are errors.
- A text block has one font and no inline runs. `<b>`, `<strong>`, `<i>`, `<em>`, `<cite>`, `<var>`, `<dfn>`, `<u>`,
  `<ins>`, `<s>`, `<strike>`, `<del>`, `<span>` and `<a>` are accepted only
  when they wrap **all** the text of their paragraph (`<p><b>Total</b></p>`); `<p>Total: <b>12</b></p>` is an error
  that tells you to split the paragraph.
- The CSS property table below is complete. There is no background, border, margin, padding, float or position, and no
  `%`, `em` or `rem` (except `em` in `letter-spacing` and `line-height`, and `%` in `line-height`).
- Images come only from `data:` URIs.

**Elements.** An element not in this table, and an attribute not listed for its element (besides `id`, `class` and
`style`), is rejected by name.

| HTML | What it becomes |
|---|---|
| `h1` to `h6` | a bold text block of 24, 20, 16, 14, 12 or 11 pt (CSS can change the size), with the `heading_last(n)` role. With `HtmlOptions::bookmarks` also a bookmark of level n: a skipped level is raised to the level of the bookmark before it plus 1, and a second page continues the first. No image, SVG or control inside a heading. |
| `p`, `div`, `blockquote`, `body`, `li` | text blocks. White space is collapsed as in a browser and `<br>` is a line break. `div`, `blockquote`, `body` and `li` may hold other blocks (they are transparent containers); `p` holds text, `br`, the inline wrappers, images, SVG and form controls. An image, SVG or control ends the text block at its place, so the text before and after it are two blocks. An empty paragraph produces no block. |
| `b`, `strong`, `i`, `em`, `cite`, `var`, `dfn`, `u`, `ins`, `s`, `strike`, `del`, `span`, `center` | no block of their own: they style the paragraph they wrap entirely. `b` and `strong` are bold; `i`, `em`, `cite`, `var` and `dfn` are italic (the slanted face of the block's family; a table ignores the slant, and a face added with `name_font` has no italic); `u` and `ins` underline, and `s`, `strike` and `del` strike through; `center` is `text-align: center`. `display: block` makes one a container. |
| `align` attribute | on `p`, `div` and `h1` to `h6` only: `left`, `center`, `right` or `justify`, the same as `text-align` (any other presentational attribute, such as `bgcolor` or `border`, is refused). |
| `pre` | a text block that keeps line breaks and spaces, in Courier unless `font-family` says otherwise. Tabs go to 8-column stops. No image or control inside. |
| `ul`, `ol`, `li` | one text block per `li`, prefixed `- ` or `1. `, `2. `, and so on. A nested list is indented by four no-break spaces (U+00A0) per level. Only `li` may be a child of a list. |
| `hr` | a 0.5 pt grey (`#808080`) rule 495 pt wide, drawn as SVG and marked decorative. |
| `table`, `thead`, `tbody`, `tr`, `th`, `td` | one table. The header is exactly one `thead` row, or else a first row made only of `th`; `tbody` and bare `tr` are the body. A cell holds text and `<br>` only (no markup, no nested table). Column widths come from `width` on a cell (a CSS length, or a plain number of pixels), a column that has none shares what the others leave of the table width (`width` on the `table`, else 495 pt), and a column given two widths, or widths that cannot add up to the table, are refused. The table is drawn in Helvetica (header bold) or in one added font chosen on the `table`; `td`, `th` and `tr` cannot set their own font, a table cannot be bold as a whole and Courier and Times are not available for tables. No `colspan`, `rowspan`, `caption`, `tfoot` or `colgroup`. |
| `img` | an image block from the `data:` URI in `src`, see Images below. `alt` becomes alt text (`alt_last`); `alt=""` makes it decorative (`artifact_last`); a blank `alt` is an error. |
| `svg` | inline SVG, parsed by `Svg::parse` (the SVG subset, see [SVG](#svg)), sized by `width` or CSS. An SVG error carries the line of the page. |
| `a href` | a link on the block whose whole content is the link: `http`, `https`, `mailto` or `#id` of an anchor of the document. A link covers one block, `<a>` inside `<a>` is an error, and an `<a>` inside running text is rejected like `<b>`. An `<a>` without `href` is a plain wrapper whose `id` is an anchor. |
| any element with `id` | `add_anchor(id)` before the first block of the element. An id must be a valid anchor name and unique within the page. |
| `input` (type `text`, `checkbox` or `radio`), `textarea`, `select` with `option`, `label` | one form field per control (see [Annotations and forms](#annotations-and-forms)). The field name is `name`, else `id`; `required`, `readonly`, `checked` and `selected` take no value. `title`, else the text of its `label` (`label for`, or a `label` that wraps the control), is the tooltip. Defaults: 200 by 20 pt, a text area 200 by 80 pt and multi-line, a check box and a radio button a 14 pt square. A radio button needs `name` (its group) and `value`; a check box takes no `value`; a drop-down's `option` `value`, if given, must equal its text, and with no `selected` option the first is selected. `optgroup`, other input types and `<form>` are refused. |
| `style`, `title`, `meta`, `html lang` | the style sheet, and the document metadata: `title` and `lang` set the title and language only if the document has none yet. `meta` takes `charset` only, and it must be `utf-8`. `html`, `head` and `body` are optional. |
| `page-break-before: always` and friends | `add_page_break` before or after the block, see CSS. |

**CSS.** Sources are `<style>` (anywhere in the page, it applies to the whole page) and the `style` attribute. A
property outside this table is rejected by name, so `color: red` fails instead of printing black text.

| Property | Values | Notes |
|---|---|---|
| `font-size` | a length, 1 to 618 pt | inherited; the default is 12 pt (16 px) |
| `font-weight` | `normal`, `bold`, or 100 to 900 (600 and up is bold) | inherited; selects the bold face of the family |
| `font-family` | a list of names, quoted or not | inherited; the first name the document knows wins (see Fonts) |
| `font-style` | `normal`, `italic`, `oblique` | inherited; `italic` and `oblique` pick the slanted face of the family (see Fonts) |
| `text-align` | `left`, `center`, `right`, `justify`, `start`, `end` | inherited; `start` is `left` and `end` is `right` |
| `color` | a colour name, `#rgb`, `#rrggbb` or `rgb(r, g, b)` | inherited; the colour of the text and of its underline or strike-through |
| `text-decoration`, `text-decoration-line` | `none`, `underline`, `line-through`, or the last two together | added to the parent's: a decoration is drawn across its descendants and cannot be switched off inside them; `overline`, `blink`, and a style, colour or thickness are refused |
| `letter-spacing` | `normal`, or a length (negative allowed) in `px`, `pt`, `pc`, `mm`, `cm`, `in` or `em` | inherited; clamped to -2 to 50 pt |
| `line-height` | `normal`, a number, or a length in the units above or `%` (a negative one is refused) | inherited; clamped to 0.8 to 3 times the font size, and to what the page's text area holds |
| `width`, `height` | a length above 0, at most 14400 pt | not inherited; `width` on `img`, `svg`, `table`, `th`, `td` and form controls, `height` on `img`, `svg` and form controls; refused by name elsewhere |
| `page-break-before`, `page-break-after`, `break-before`, `break-after` | `always` or `page` (a page break); `auto` and `avoid` are accepted and do nothing | block elements only; the `page-break-*` and `break-*` spellings set the same thing |
| `display` | `none` (the element and its subtree are skipped), `block`, `inline` | `inline` only on an element that is already inline; on a block element, `li`, or a part of a list, table or drop-down it is refused (there, only `none` is accepted) |

- **Lengths** are a number with `px` (1 px = 0.75 pt), `pt`, `pc` (12 pt), `mm`, `cm` or `in`; a bare `0` is 0 pt. `%`,
  `em`, `rem`, `vw`, a missing unit, a negative number and `auto` are rejected, except that `letter-spacing` takes `em`
  and `line-height` takes `em`, `%` and a plain number, all of the element's own font size. A `width` or `height`
  attribute is a plain number of CSS pixels (`%` and units are refused), and CSS wins over it.
- **Text style.** `text-align`, `color`, `text-decoration`, `letter-spacing` and `line-height` style a whole text block
  (a paragraph, heading, list item or `pre`), a block that is a link included, not a part of one: they are one
  `TextStyle` per block, which the Rust core also offers as `Document::style_last` (the C ABI and the wrappers reach it
  only through HTML). A table and a form field take none of them. An out-of-range `letter-spacing` or `line-height` is
  clamped, not refused.
- **Selectors** are one type (`p`), class (`.note`) or id (`#top`) selector per rule, in comma lists, at most 1000 in all.
  Combinators, compound selectors (`p.note`), attribute selectors, pseudo-classes, `*`, `@` rules (`@import`,
  `@media`, `@page`) and `!important` are rejected. `inherit`, `initial`, `unset` and `revert` are rejected too.
- **Cascade.** Rules apply by specificity (id, then class, then type), then source order; the `style` attribute beats
  every rule. `font-size`, `font-weight`, `font-style`, `font-family`, `text-align`, `color`, `letter-spacing` and
  `line-height` inherit; the other properties do not (`text-decoration` is added to the parent's). The built-in rules
  are the heading sizes and bold, `b` and `strong` bold, `i`, `em`, `cite`, `var` and `dfn` italic, `u` and `ins`
  underlined, `s`, `strike` and `del` struck through, `center` centred, and `pre` in monospace; an author rule on the
  same element wins.
- **Sizes of images and SVG.** With no `width` or `height`, an image is its pixel width times 0.75 and an SVG its own
  width, at most the 495 pt text width. One of `width` and `height` fixes the other by the aspect ratio; given both, they
  must keep it within 5 %, or the page is refused.

**Images, and no network or file access.** An `img` takes `src="data:image/jpeg;base64,..."` (the JPEGs `Image::jpeg`
accepts), `data:image/png;base64,...` (the PNGs `Image::png` accepts; one with transparency gets a soft mask) or
`data:image/svg+xml` (base64 or percent-encoded). Any other media type, GIF included, and any `src` that is not a
`data:` URI (`http:`, `https:`, `file:`, a relative path) is refused by name without being opened. A PNG is much larger
decoded than in the page, so one that would decode (pixels and mask) to more than the `max_content_bytes` the document
has left after the images it already holds is refused from its header, with its line, before it is inflated (the
document could never render), and `add_html` changes nothing. A JPEG is held as it comes and is never refused here, but
its bytes count against a PNG after it.
Nothing in the input can make the library read a file or open a socket: `<link rel="stylesheet">`, `@import`,
`<iframe>`, `<object>`, `<script>` and `on*` attributes are rejected, no CSS property takes a URL, and nothing runs.
The tests check it with a named pipe that must not be opened and a listener that must not be connected to.

**Fonts: `font-family` and `name_font`.** Text is Helvetica unless `font-family` says otherwise. The first name in the
list that the document knows wins, and a list with no known name is an error. `Helvetica`, `Arial` and `sans-serif` are
the built-in Helvetica faces, `Courier`, `Courier New` and `monospace` the Courier faces, and `Times`, `Times New Roman`,
`Georgia` and `serif` the Times faces; `font-style: italic` or `oblique` (and `<i>`, `<em>`) picks the slanted face of
the family. `Document::name_font(name, font)` gives
an added font (`add_font`) a name, and CSS can then use it. Names compare without regard to ASCII case or runs of
white space, and a registered name beats a built-in alias (so on a PDF/A page `name_font("Arial", font)` makes `Arial`
mean an embedded font). A regular and a bold face are two registrations, `Name` and `Name Bold`: bold text in a
registered family (a heading, `<b>`, `font-weight: bold`) needs `Name Bold`, or the page is refused naming it, and
`font-weight: normal` avoids it. A name is 1 to 64 bytes with no control character, comma, quote or backslash, at most
256 names per document; an invalid name, a taken name or a font of another document is `Error::BadFont`.

```rust
use pdfgen_core::{Document, HtmlOptions};

let mut doc = Document::new();
let font = doc.add_font(std::fs::read("DejaVuSans.ttf")?)?;
doc.name_font("DejaVu Sans", font)?;
let mut options = HtmlOptions::default();
options.bookmarks = true;
doc.add_html(r##"<!DOCTYPE html>
<html lang="en">
<head>
  <title>Quarterly report</title>
  <style>
    p { font-family: "DejaVu Sans" }
    .note { font-size: 10pt }
  </style>
</head>
<body>
  <h1 id="top">Quarterly report</h1>
  <p>Totals by region.</p>
  <table>
    <thead><tr><th>Region</th><th>Total</th></tr></thead>
    <tbody><tr><td>North</td><td>1200</td></tr></tbody>
  </table>
  <p class="note"><a href="#top">Back to the top</a></p>
</body>
</html>"##, &options)?;
let pdf = doc.render()?;
```

`HtmlOptions` is `non_exhaustive`: start from `HtmlOptions::default()` (`bookmarks` is `false`) and assign the fields.

The wrappers take the page as a string (Python and Node.js also accept bytes) and the one option, `bookmarks`, which is
`PDFGEN_HTML_BOOKMARKS` (1) in the C ABI `flags`. `pdfgen_doc_name_font(doc, name, font)` takes the code that
`pdfgen_doc_add_font` returned; a built-in code, another document's code, a bad or taken name or a 257th name is
`PDFGEN_ERR_ARG` (`-3`). A page that is outside the subset, or over 16 MiB, is `PDFGEN_ERR_CORE` (`-4`), with the line
and the feature in `pdfgen_last_error()` (the messages are those under Errors, below). In every case the document is
unchanged, and the wrapper raises its usual error (`PdfException` in .NET and Java, `PdfError` in Node.js and Python,
an `error` in Go).

```csharp
doc.NameFont("DejaVu Sans", font);                    // .NET: font is the PdfCustomFont from AddFont
doc.AddHtml(html, bookmarks: true);
```

```js
doc.nameFont('DejaVu Sans', font);                    // Node.js
doc.addHtml(html, { bookmarks: true });
```

```python
doc.name_font("DejaVu Sans", font)                    # Python
doc.add_html(html, bookmarks=True)
```

```java
doc.nameFont("DejaVu Sans", font);                    // Java: addHtml(html) is the same with bookmarks off
doc.addHtml(html, true);
```

```go
err = doc.NameFont("DejaVu Sans", font)               // Go
err = doc.AddHtml(html, true)
```

```c
pdfgen_doc_name_font(doc, "DejaVu Sans", font_code);  /* C: font_code from pdfgen_doc_add_font */
pdfgen_doc_add_html(doc, (const uint8_t *)html, strlen(html), PDFGEN_HTML_BOOKMARKS);
```

**Errors.** A page that is outside the subset fails with `Error::BadHtml`, which displays as `bad html: line N: ...`
with the element, attribute, property or value. `add_html` is all or nothing: the page is converted completely before
the document is touched, so on an error the document (blocks, links, roles and metadata) is unchanged. The blocks are
then checked like hand-added ones when `render` runs (a duplicate anchor or field name, a PDF/UA rule). These are the
messages for common mistakes, after `bad html: `:

| Input | Error |
|---|---|
| `<p>Total: <b>12</b></p>` | `line 1: <b> formats only part of its paragraph, and pdfgen draws a paragraph in one font: split the paragraph so that <b> wraps all of one (for example <p><b>text</b></p>)` |
| `<p style="float: left">x</p>` | `` line 1: property `float` is not supported (supported: font-size, font-weight, font-family, font-style, text-align, color, text-decoration, letter-spacing, line-height, width, height, page-break-before, page-break-after, break-before, break-after, display) `` |
| `<p style="margin: 4pt">x</p>` | `` line 1: property `margin` is not supported (the paragraph gap is fixed; margins cannot be set) `` |
| `<p style="font-size: 1.2em">x</p>` | `` line 1: unit `em` of font-size is not supported (use px, pt, pc, mm, cm or in) `` |
| `div p { font-size: 9pt }` on line 3 of a `<style>` | `` line 3: selector `div p` is not supported: combinators (descendant, `>`, `+`, `~`) are not allowed `` |
| `@import url(x.css);` on line 2 of a `<style>` | `` line 2: at-rule `@import` is not supported `` |
| `<img src="https://example.com/logo.png">` | `line 1: <img src="https://example.com/logo.png"> is not a data: URI; pdfgen reads only images embedded in the page and never opens files or the network (use data:image/jpeg;base64,..., data:image/png;base64,... or data:image/svg+xml)` |
| `<img src="data:image/gif;base64,...">` | `` line 1: <img src> media type `image/gif` is not supported: an <img> needs a JPEG (data:image/jpeg;base64,...), a PNG (data:image/png;base64,...) or an SVG (data:image/svg+xml); GIF and other formats are not embedded `` |
| a PNG on line 2 that would decode to more than the content limit leaves | `line 2: <img>: bad png: the decoded image would take 700000 bytes, over the 300000 byte limit` |
| `<form>` on line 3 | `line 3: <form> is not supported: forms are not supported (pdfgen writes no submit action); put the controls directly in the page` |
| `<script>1</script>` | `line 1: <script> is not supported` |
| `<p class=note>x</p>` | `` line 1: attribute `class` of <p> must have a quoted value `` |
| `<div>` that is never closed | `line 1: unclosed element <div>: no </div> before the end of the input` |
| `<p>caf&eacute;</p>` | `` line 1: unknown entity `&eacute;` `` |
| `<table><tr><td colspan="2">x</td></tr></table>` | `` line 1: attribute `colspan` of <td> is not supported (pdfgen tables have no spanning cells) `` |
| `<p style="font-family: Georgia, serif">x</p>` | `` line 1: font-family `Georgia, serif` has no name this document knows; register a font with name_font, or use Helvetica, Arial, sans-serif, Courier, Courier New, monospace, Times, Times New Roman, Georgia or serif `` |

**Limits.** The page is at most 16 MiB, 200 000 elements and 64 levels deep, with at most 64 names in a `class`
attribute and 128 attributes on an element. A style sheet has at most 1000 selectors, a declaration block or `style`
attribute at most 256 declarations, and a `font-family` at most 32 names; the text of one `pre` is at most 4 MiB after
tabs and spaces are expanded. Entities are the five XML ones (`&amp; &lt; &gt; &quot; &apos;`),
`&nbsp; &copy; &reg; &mdash; &ndash; &hellip; &lsquo; &rsquo; &ldquo; &rdquo; &bull; &euro; &trade;` and numeric
references (a carriage return reference, `&#13;`, is an error); any other is an error. `<!DOCTYPE html>` is allowed once, comments are skipped, and `<script>`,
`<template>`, `<?...?>` and CDATA are errors.

**With the other features.** `add_html` appends to the document, so it mixes with `add_text`, `add_table` and the
other calls and can be called more than once. Ids become anchors and `a href="#id"` links to them; headings carry the
PDF/UA heading role, `img alt` the alternative text and `hr` the decorative role, and a page of headings, text, tables
and images with alt text passes the PDF/UA check, but an `img` with no `alt` is refused when `render` runs in PDF/UA
mode. In PDF/UA and PDF/A mode every text block needs an added font, so register fonts with `name_font` and set
`font-family` on `body` (the regular and `Name Bold` for headings); a nested list or an indented `pre` also needs a
glyph for U+00A0 in that font. Form controls follow the rules of [Annotations and forms](#annotations-and-forms): PDF/A
refuses every field, and PDF/UA a text field and a drop-down.

Not supported, on purpose: HTML5 error recovery, inline formatting inside a paragraph (inline runs: text colour,
alignment, decoration and the rest apply to a whole paragraph), backgrounds, borders, margins and padding, floats,
positioning, flex and grid, columns, media queries, units other than `px`, `pt`, `pc`, `mm`, `cm` and `in` (`em` and `%`
only where the CSS table says), styled tables and form fields, cell spans, nested tables, scripts, external resources,
and right-to-left text or shaping.

### Encryption

A document can be encrypted with AES-256: the standard security handler of PDF 2.0, revision 6 (`/V 5 /R 6`, crypt
filter `AESV3`). It is in the Rust core and the C ABI; the five wrappers do not have it yet. Design and the list of what is not
supported: `docs/design/encryption.md`.

```rust
use pdfgen_core::{Document, Encryption, Font, Permissions};

let mut doc = Document::new();
doc.add_text("Confidential", Font::Helvetica, 12.0);
doc.set_encryption(Some(Encryption::new("open sesame", "owner secret", Permissions::PRINT)))?;
let pdf = doc.render()?; // another file every time: the key, salts and IVs are random
```

| Where | Set | Read |
|---|---|---|
| Rust | `Document::set_encryption(Option<Encryption>)` | `Document::encryption()` |
| C ABI | `pdfgen_doc_set_encryption(doc, level, user_password, owner_password, permissions)`; `level` is `PDFGEN_ENCRYPT_OFF` (0) or `PDFGEN_ENCRYPT_AES256` (1) | none |

**Passwords.** The *user password* opens the file with the permissions below; the *owner password* opens it with every
right. An empty user password lets anyone open the file (the restrictions still apply); an empty owner password means
the same as the user password (in C, a NULL pointer is the empty password). A password is UTF-8 of at most 127 bytes
with no control character (C0, DEL or C1, NUL included): a longer one is an error, not cut. **Full SASLprep, which
ISO 32000-2 asks for, is not implemented:** the bytes are used as they are, so use printable ASCII for a password that
must open in every reader. qpdf 11.3, Ghostscript 10.00 and pdfcpu 0.16.4 open files with `café`, `中文pw`, 127-byte
passwords and `#`, `%`, `\`, `(`, `)` and spaces; a reader that normalises a password differently from how it was
typed would not.

**Permissions** are a sum of flags, `Permissions` in Rust and `PDFGEN_PERM_*` in C (`PERM_ALL` is 255). Each is a bit of
the `/P` entry (counted from 1); bits 1 and 2 are clear and bits 7, 8, 10 and 13 to 32 are set as ISO 32000-2 Table 22
says. Bit 10 is set whatever is asked: PDF 2.0 deprecates it and requires a writer to set it, so `PERM_ACCESSIBILITY` has
no effect (a value with and without it gives the same file) and 128 of the 256 values differ. The permissions are
*restricted* when any other flag is missing.

| Flag | Value | `/P` bit | Lets a reader that has the user password |
|---|---|---|---|
| `PERM_PRINT` | 1 | 3 | print |
| `PERM_MODIFY` | 2 | 4 | change the content |
| `PERM_COPY` | 4 | 5 | copy or extract text and graphics |
| `PERM_ANNOTATE` | 8 | 6 | add or change annotations |
| `PERM_FILL_FORMS` | 16 | 9 | fill in form fields |
| `PERM_ACCESSIBILITY` | 32 | 10 | extract text for assistive technology: always granted, the flag changes nothing |
| `PERM_ASSEMBLE` | 64 | 11 | insert, rotate or delete pages |
| `PERM_PRINT_HQ` | 128 | 12 | print a faithful copy (with `PERM_PRINT`) |

**Rules.** Let the *effective owner* be the owner password, or the user password if that is empty (in C, NULL).
`set_encryption` refuses, with `Error::BadEncryption` (C: `PDFGEN_ERR_CORE`, the reason in `pdfgen_last_error()` and
never a password; the old settings kept): an empty user password with permissions that are not restricted (anyone opens
the file with every right, so encryption adds nothing; this includes both passwords empty with all permissions);
restricted permissions with an effective owner equal to the user password (whoever opens the file as the user is also
the owner, so the restrictions bind nobody; this includes both empty); a password with a control character. An empty
user password with a different, non-empty owner password and restricted permissions is valid: anyone can open the file,
only the owner can change or copy it. In C a level other than 0 or 1, a `permissions` outside 0 to 255 and a password over
127 bytes are `PDFGEN_ERR_ARG`, and a password that is not UTF-8 is `PDFGEN_ERR_UTF8`. A C string ends at its first NUL, so
a C password cannot hold one. `render` fails with `Error::BadPdfa` in PDF/A mode (PDF/A forbids encryption); PDF/UA mode
works with any permissions, since assistive technology can always read the file. `Error::BadEncryption` is a new variant,
so a `match` on `Error` that lists every variant needs a new arm.

**Randomness.** The file key (32 bytes), the salts and the IV of every string and stream come from the operating system
(`getrandom`) at each `render`, so two renders of one document differ and both open with the same passwords; that is the
only non-determinism, and `render` fails with `Error::BadEncryption` if the system gives no random bytes. An unencrypted
document renders to the same bytes as before. `Document::render_with_entropy` (hidden from the docs) takes the source as a
closure, for tests.

**What this is not.** The permissions are a request to the reader, not enforcement: qpdf 11.3 decrypts a file with the user
password whatever they say, and Ghostscript draws a page with none. AES-CBC does not detect a changed file. The key and the
passwords are not wiped from memory. Not supported: RC4 and AES-128, the public-key handler, an unencrypted `/Metadata`, and
encrypting a PDF you already have.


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

Encryption (AES-256; see [Encryption](#encryption) for what the permissions are and are not):

```csharp
doc.SetEncryption("user pw", "owner pw", PdfPermissions.Print | PdfPermissions.Copy);
byte[] pdf = doc.Render();    // doc.ClearEncryption() switches it off again
```

`null` and `""` are the same (no password). A NUL or an unpaired surrogate in a password throws `ArgumentException`
before the call; the refusals of the Rust API come back as `PdfException` (code -3 or -4).

Failures throw `PdfException` with the native message and the C error code in
`Code`. `PdfDocument` is not thread-safe for concurrent builds; use one per thread. `Dispose` and the
finalizer wait for a native call in flight on another thread. The native library
must be next to your assembly: it is loaded from the assembly directory only, not from the loader path
or `PATH` (on Linux a copy on `LD_LIBRARY_PATH` is not found). The test project copies it
from `target/release/`.

### Reading back

Each setter has a reader and none changes the document. Unset is `null`, not an error.

```csharp
var page = doc.GetPage();                                    // PdfPageSetup(Width, Height, MarginTop, ...), in points
string? title = doc.GetMetadata(PdfMetadataField.Title);     // null when unset
DateTimeOffset? created = doc.GetCreated();                  // keeps the offset it was set with; also GetModified()
string? footer = doc.GetPageText(PdfPageSlot.FooterCenter);  // "Page {page}" as written, not expanded
PdfBandStyle band = doc.GetPageBandStyle(PdfBand.Footer);    // band.Font is a PdfFont or the PdfCustomFont from AddFont; band.Size
PdfPageNumbering n = doc.GetPageNumbering();                 // FirstPageNumber, SkipFirstPage
PdfaLevel a = doc.GetPdfa(); PdfUaLevel ua = doc.GetPdfUa();
PdfEncryptionInfo enc = doc.GetEncryption();                 // Enabled, Permissions; never the passwords
string name = doc.GetFontName(PdfFont.HelveticaBold);        // "Helvetica-Bold"; an added font gives the name its file declares
float w = doc.TextWidth("Hello", PdfFont.Helvetica, 12f);    // 27.336; also TextWidth(text, customFont, size)
```

`TextWidth` measures one line: a newline is one more character, and a character outside WinAnsi counts as `?`.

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

Encryption (AES-256; see [Encryption](#encryption) for what the permissions are and are not):

```python
from pdfgen import Permission

doc.set_encryption("user pw", "owner pw", Permission.PRINT | Permission.COPY)
pdf = doc.render()                # doc.clear_encryption() switches it off again
```

`None` and `""` are the same (no password). A NUL or a lone surrogate in a password raises `ValueError`, and `bytes`
raises `TypeError`, before the call; the refusals of the Rust API come back as `PdfError` (code -3 or -4).

Failures raise `PdfError` with the native message and the C error code in `code`.
Arguments ctypes would silently mangle (NUL in a string, an out-of-range unsigned
integer) raise `ValueError` before reaching the library. A `str` subclass is encoded by `str`, not by its own
`encode`, and the NUL check reads the bytes that are sent, so neither an override of `encode` nor one of `__contains__`
changes what the library is given or how long it is told that is. Use `with` or `close()` to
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

### Reading back

```python
doc.get_metadata(MetadataField.TITLE)    # "Report"; None when unset
doc.get_created()                        # aware datetime, offset kept; None when unset (also get_modified())
doc.get_page()                           # PageSetup(width, height, margin_top, margin_right, margin_bottom, margin_left)
doc.get_page_text(PageSlot.HEADER_LEFT)  # text as set, {page} unexpanded; None when empty
doc.get_page_band_style(Band.FOOTER)     # BandStyle(font=Font | CustomFont, size)
doc.get_page_numbering()                 # PageNumbering(first_page_number, skip_first_page)
doc.get_pdfa(); doc.get_pdfua()          # PdfaLevel / PdfUaLevel
doc.get_encryption()                     # EncryptionInfo(enabled, permissions); passwords are not readable
doc.font_name(Font.COURIER)              # "Courier"; also takes a CustomFont
doc.text_width("Hello", Font.HELVETICA, 12)   # 27.336 points
```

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

Encryption (AES-256; see [Encryption](#encryption) for what the permissions are and are not):

```java
doc.setEncryption("user pw", "owner pw", EnumSet.of(Permission.PRINT, Permission.COPY));
doc.setEncryption("user pw", "owner pw");                          // every permission: the user password may not be empty
doc.setEncryption(null, "owner pw", EnumSet.of(Permission.PRINT)); // anyone opens it, only the owner may copy or change it
doc.clearEncryption();                                             // render in the clear again
```

`null` and `""` are the same (no password). A NUL or an unpaired surrogate in a password throws
`IllegalArgumentException` before the call; the refusals of the Rust API throw `PdfException` (code -3 or -4).

Failures throw `PdfException` with the native message and the C error code in
`code()`. Arguments the C layer would mangle (a NUL in a string, a negative value for
an unsigned parameter) throw `IllegalArgumentException` before the call, and null
arguments throw `NullPointerException`. Use try-with-resources or `close()` to free
native memory; a `Cleaner` frees anything left over. A closed object throws
`IllegalStateException`. A document or table is not thread-safe for concurrent builds; use one per thread.
`close()` waits for a native call in flight on another thread.

The library is not searched for: set `PDFGEN_LIB` to its path (a relative path is resolved against the
current directory), or the first call throws
`UnsatisfiedLinkError`. Only the environment variable is read; a JVM system property of that name does nothing.
Surefire sets `PDFGEN_LIB` from the Maven property `pdfgen.lib` (default `target/release/libpdfgen_ffi.so`); override
it with `mvn -Dpdfgen.lib=...`. The Surefire
configuration passes `--enable-native-access=ALL-UNNAMED` to the JVM; running without
that flag was not tested. The build sets `maven.compiler.release` to 25, and the tests
ran on JDK 25 only (Temurin in CI, Microsoft build 25.0.5.1 locally); the API is final from Java 22, but 22 to 24 are untested. On
Debian with Microsoft's package feed: `sudo apt install msopenjdk-25 maven`.

The Java tests write every PDF to `java/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks run
separately over that directory with the `external_pdfs` test shown under Build and
test. `license-check.py` reads each resolved package's license from its POM and
exits 1 unless it is one of the seven allowed licenses.

Maven has no lock file of its own. `pom.xml` pins every plugin the build runs, and `java/maven.lock` holds the SHA-256
of every jar a build downloads: the test dependencies, the plugins and what they need, and Surefire's TestNG provider.
`python3 dependency-lock.py` builds and tests in an empty local repository and exits 1 if a downloaded jar is not in the
lock or differs from it; `--update` rewrites the lock. CI gives every Maven step one local repository
(`-Dmaven.repo.local`) and runs `python3 dependency-lock.py --repo DIR` on it, so the jars it checks are the jars the
build used and the tests run once; `-C` also makes a checksum that disagrees with the one Central publishes an error.
Make the lock with the oldest Maven in use: 3.8.7 downloads one jar (`plexus-utils` 1.1) that 3.9.11 and 3.10.2 do
not, and a lock made with it passes on all three. POMs are not locked: a POM only chooses which jars come down, and a
jar that is not in the lock fails. The check runs after the build, so it fails the run rather than stopping a plugin
from running; Maven itself, the JDK and the machine are not covered.

### Reading back

```java
PageSetup page = doc.getPage();                          // record: width, height, marginTop/Right/Bottom/Left
String title = doc.getMetadata(MetadataField.TITLE);     // UTF-8 as stored; null if unset
OffsetDateTime created = doc.getCreated();               // null if unset; keeps the offset (getModified() too)
String footer = doc.getPageText(PageSlot.FOOTER_LEFT);   // as written: {page} is not expanded
BandStyle band = doc.getPageBandStyle(PageBand.HEADER);  // font() is a Font or the CustomFont you added; size()
PageNumbering n = doc.getPageNumbering();                // firstPageNumber (long), skipFirstPage
PdfaLevel a = doc.getPdfa();   PdfUaLevel ua = doc.getPdfUa();
EncryptionInfo e = doc.getEncryption();                  // enabled(), permissions() (empty when off); never the passwords
String name = doc.fontName(Font.HELVETICA);              // "Helvetica"; fontName(customFont) is the name the file declares
float w = doc.textWidth("Hello", Font.HELVETICA, 12f);   // 27.336; also (text, CustomFont, size) and (text) = 12 pt Helvetica
```

A drop-down selects nothing with `addDropdown(name, choices, OptionalInt.empty())` (`-1` still works).

## Use from Go

The module in `go/` links `libpdfgen_ffi.so` through cgo, the same C ABI the other
wrappers use. It has no third-party modules: `go.mod` has no `require` lines and there
is no `go.sum`.

### Install

The module is Go source that links the native library and does not contain it, so build the library from the tag of
the module version you require. It needs Rust and a C compiler (`cc`).

```bash
# The library: a clone of the tag, built in release mode.
git clone --branch v0.8.3 https://github.com/patcsy88/pdfgen
(cd pdfgen && cargo build --release --locked -p ffi)    # -> pdfgen/target/release/libpdfgen_ffi.so

# The module, in your own Go project.
go get github.com/patcsy88/pdfgen/go@v0.8.3

# Build with the library's directory for the linker, and run with it on the loader path.
LIB=$PWD/pdfgen/target/release
CGO_LDFLAGS="-L$LIB" go build -o report .
LD_LIBRARY_PATH=$LIB ./report
```

Both are needed. The module's own flag, `-L${SRCDIR}/../target/release`, resolves only inside a checkout of this
repository, because a module holds the contents of `go/` alone: without `CGO_LDFLAGS` the link fails
(`cannot find -lpdfgen_ffi`). Without the loader path the program builds but stops at start-up with
`error while loading shared libraries: libpdfgen_ffi.so`. `go test` needs both as well. To fix the directory in
the binary instead of setting `LD_LIBRARY_PATH`, add `-Wl,-rpath,$LIB` to `CGO_LDFLAGS`; that path is the one on the
build machine. Tried on Linux with Go 1.27.4, the module from the Go proxy and a clone of `v0.8.0`. The cgo flags are
declared for Linux and macOS (the macOS line has not been run on a Mac by hand; the `platforms` CI job runs it); Windows
is not declared.

### Use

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

Encryption (AES-256; see [Encryption](#encryption) for what the permissions are and are not):

```go
err := doc.SetEncryption("user pw", "owner pw", pdfgen.PermPrint, pdfgen.PermCopy) // no permissions given means PermAll
err = doc.ClearEncryption()                                                         // render in the clear again
```

An empty string is no password. A NUL in a password is rejected before the call; the refusals of the Rust API are
`*pdfgen.Error` with code -3 or -4.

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
library on the loader path at run time, e.g. `LD_LIBRARY_PATH=target/release` (`DYLD_LIBRARY_PATH` on macOS).
The tests ran on Go 1.27.4 locally, also under `-race`; CI runs Go 1.24, the `go 1.24` directive's floor, and the
current stable release on Linux, and the current stable release on Linux arm64 and macOS. Only Linux and macOS are declared
in the cgo flags.

The Go tests write every PDF to `go/test-output/` (git-ignored) and require
`qpdf --check` to pass on each. The Arlington and content-stream checks run
separately over that directory with the `external_pdfs` test shown under Build and
test.

### Reading back

```go
title, ok, _ := d.GetMetadata(pdfgen.MetadataTitle) // ok == false when unset
created, ok, _ := d.GetCreated()                    // time.Time with its offset; ClearCreated() / ClearModified() unset it
page, _ := d.GetPage()                              // PageSetup{Width, Height, Margin*}
st, _ := d.GetPageBandStyle(pdfgen.BandFooter)      // st.Font, or st.CustomFont for a font from AddFont
enc, _ := d.GetEncryption()                         // Enabled, Permissions; never the passwords
name, _ := d.FontNameWithFont(f)                    // PostScript name of an added font
w, _ := d.TextWidth("Hello", pdfgen.Helvetica, 12)  // 27.336; TextWidthWithFont for an added font
```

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

Encryption (AES-256; see [Encryption](#encryption) for what the permissions are and are not):

```js
import { Permission } from './node/src/index.js';

doc.setEncryption('user pw', 'owner pw', Permission.Print | Permission.Copy);
writeFileSync('secret.pdf', doc.render());   // doc.clearEncryption() switches it off again
```

`null`, `undefined` and `''` are the same (no password). A NUL, a lone surrogate or a non-string password throws
`TypeError` before the call; the refusals of the Rust API throw `PdfError` (code -3 or -4).

Failures throw `PdfError` with the native message and the C error code in `code`.
A non-string argument, or a string containing a NUL (which the C layer would
silently truncate), throws `TypeError` before the call.
A method that takes your objects (field options, a font, a table, a `Date`, an array of cells) reads each value once
and reads the document's handle last, in the native call itself. A `CustomFont` or `PdfTable` is taken from its
private state, so a forged one (`Object.create(PdfTable.prototype)`, a Proxy) or a subclass that overrides a getter is
refused or ignored; a `Date` is read by the engine, not by its methods; cells are copied before the call. Code of yours
that runs during a call (a getter) and disposes the document makes the call throw `disposed`; native code is never
reached with a freed handle.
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

### Reading back

```js
doc.getPage();                           // { width, height, marginTop, marginRight, marginBottom, marginLeft }
doc.getMetadata(MetadataField.Title);    // string, or null if unset
doc.getCreated();                        // Date or null (the instant; getMetadata(MetadataField.Created) keeps the +08:00 text)
doc.getPageText(PageSlot.FooterCenter);  // string or null; '{page}' comes back as written
doc.getPageBandStyle(Band.Header);       // { font, size }: a Font value, or the CustomFont addFont returned
doc.getPageNumbering();                  // { firstPageNumber, skipFirstPage }
doc.getPdfa(); doc.getPdfUa();           // PdfaLevel / PdfUaLevel values
doc.getEncryption();                     // { enabled, permissions }; the passwords can not be read back
doc.fontName(font);                      // 'Helvetica' ... or the name an added font declares
doc.textWidth('Hello', Font.Helvetica, 12);   // 27.336 (points)
doc.save('report.pdf');                  // render(), then write; a failed render creates or changes no file
```

A float comes back as a 32-bit value (`getPage()` returns `Math.fround(10.1)` for a margin set to 10.1).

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
  the worker that created it. Nothing can overlap a call with `dispose()` on one worker except code of yours that
  the call runs (a getter, a `Date` subclass); that makes the call throw, as described under Use from Node.js.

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
five wrapper declarations, and exits 1 on any difference. For the header it also
compares `PDFGEN_OK`, the `PDFGEN_ERR_*` codes and the order of `Font::ALL` with `ffi/src/lib.rs` and `core/src/lib.rs`.
Each wrapper's own enum, class or constant block (fonts, limits, metadata fields, page slots, bands, PDF/A and PDF/UA
levels, annotation kinds, and where a wrapper names them link kinds, field flags and the HTML bookmark flag) is compared
with the header: it must hold exactly that family's constants, with the same values. A link kind, field flag or bookmark
flag that a wrapper passes as a literal at the call site has no declaration to compare and is not checked. Signedness and
pointee types are not compared.

- Handles are opaque pointers. Free each with its matching `*_free`; passing NULL
  to a `*_free` function is a no-op.
- Functions returning `int` return `0` on success and a negative code on failure:
  `-1` null pointer, `-2` invalid UTF-8, `-3` bad argument, `-4` error from the
  core (for example a row with more cells than columns, reported at render),
  `-5` internal panic (panics never cross the boundary).
- `pdfgen_last_error()` returns the message for the calling thread, valid until the
  next call on that thread. Do not free it.
- Strings are NUL-terminated UTF-8. Font codes: `0` Helvetica, `1` Helvetica-Bold,
  `2` Courier, `3` Courier-Bold, `4` Helvetica-Oblique, `5` Helvetica-BoldOblique, `6` Courier-Oblique,
  `7` Courier-BoldOblique, `8` Times-Roman, `9` Times-Bold, `10` Times-Italic, `11` Times-BoldItalic; a code from
  `pdfgen_doc_add_font` is 12 or more.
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
| `pdfgen_doc_add_image_png(doc, data, len, width_pt)` | decode a PNG (alpha becomes a soft mask) |
| `pdfgen_doc_add_svg(doc, data, len, width_pt)` | add an SVG (UTF-8 text) as vector graphics; parsed at the call |
| `pdfgen_table_new(widths, ncols, font_size)` / `pdfgen_table_free(t)` | table builder; NULL on error |
| `pdfgen_table_set_header(t, cells, n)` / `pdfgen_table_add_row(t, cells, n)` | fill the table |
| `pdfgen_doc_add_table(doc, t)` | copy the table into the document |
| `pdfgen_doc_set_limit(doc, id, value)` / `pdfgen_doc_get_limit(doc, id, &value)` | lower or read one per-document limit (`PDFGEN_LIMIT_*`) |
| `pdfgen_doc_set_page(doc, width, height, margin_top, margin_right, margin_bottom, margin_left)` | set the page size and margins of every page, in points |
| `pdfgen_doc_set_pdfua(doc, level)` | PDF/UA level of `render` (`PDFGEN_PDFUA_OFF`, `PDFGEN_PDFUA_2`) |
| `pdfgen_doc_set_encryption(doc, level, user_password, owner_password, permissions)` | AES-256 encryption of `render` (`PDFGEN_ENCRYPT_OFF`, `PDFGEN_ENCRYPT_AES256`); NULL user password is the empty one, NULL owner password means the user's; `permissions` is a sum of `PDFGEN_PERM_*` (0 to 255) |
| `pdfgen_doc_heading_last(doc, level)` / `pdfgen_doc_alt_last(doc, text)` / `pdfgen_doc_artifact_last(doc)` | role of the last block: heading 1 to 6, alternative text, decorative |
| `pdfgen_doc_set_metadata(doc, field, value)` | set or clear (NULL or `""`) one metadata field (`PDFGEN_META_*`); the dates are ISO 8601 strings |
| `pdfgen_doc_add_anchor(doc, name)` / `pdfgen_doc_add_bookmark(doc, title, level)` | name a place; add an outline entry for the place of the next content |
| `pdfgen_doc_link_last(doc, kind, target)` | make the last text, image or SVG block a link (`PDFGEN_LINK_URI`, `PDFGEN_LINK_ANCHOR`) |
| `pdfgen_doc_annotate_last(doc, kind, contents)` | annotate the last block (`PDFGEN_ANNOT_HIGHLIGHT`, `_UNDERLINE`, `_STRIKEOUT`, `_NOTE`) |
| `pdfgen_doc_add_text_field(...)` / `pdfgen_doc_add_checkbox(...)` / `pdfgen_doc_add_radio(...)` / `pdfgen_doc_add_dropdown(...)` / `pdfgen_doc_add_listbox(...)` / `pdfgen_doc_add_push_button(...)` / `pdfgen_doc_add_signature_field(...)` | add a form field as a block (`PDFGEN_FIELD_FLAG_*`; a push button takes a `PDFGEN_BUTTON_*` action) |
| `pdfgen_doc_name_font(doc, name, font)` / `pdfgen_doc_add_html(doc, html, len, flags)` | name an added font for CSS `font-family`; add an HTML page (UTF-8, `len` bytes, at most 16 MiB; `PDFGEN_HTML_BOOKMARKS`) |
| `pdfgen_doc_get_page(doc, &w, &h, &mt, &mr, &mb, &ml)` / `pdfgen_doc_get_pdfa(doc, &level)` / `pdfgen_doc_get_pdfua(doc, &level)` / `pdfgen_doc_get_encryption(doc, &level, &permissions)` | read back the page, the PDF/A and PDF/UA levels, the encryption level and permissions (the passwords are never readable) |
| `pdfgen_doc_get_metadata(doc, field, &data, &len)` / `pdfgen_doc_get_page_text(doc, slot, &data, &len)` | read a metadata field or a header/footer slot as UTF-8 text; unset is `*data == NULL`, `*len == 0`; otherwise `*len` counts the NUL and the buffer is freed with `pdfgen_buffer_free(data, len)` |
| `pdfgen_doc_get_page_band_style(doc, band, &font, &size)` / `pdfgen_doc_get_page_numbering(doc, &first, &skip_first)` | read the header or footer band's font code and size, and the page numbering |
| `pdfgen_doc_font_name(doc, font, &data, &len)` / `pdfgen_doc_text_width(doc, text, font, size, &width)` | the PostScript name of a font code, and the width in points of one line of text exactly as `add_text` would set it (a character outside WinAnsi is measured as `?` in the built-in faces) |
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
layers, all inside `cargo test`, plus two optional ones:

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
4. **Pixels** (Ghostscript, `core/tests/svg_pixels.rs`, `core/tests/annotations.rs`, `core/tests/forms.rs`): SVG
   output is rasterised at 72 dpi with no anti-aliasing and a few pixels are read well away from any
   edge, because no structure checker sees a flipped y axis, a wrong `viewBox` mapping or a
   wrong arc. The same is done for annotations and fields: a highlight tints the pixels under its quad and not above
   it, an underline and a strike-out are drawn at their rows, the note icon is in the margin, a checked box differs
   from an unchecked one, a radio dot, a text field's border and text, and a drop-down's option and arrow. The tests skip with a notice when `gs` is missing, and fail instead when
   `PDFGEN_REQUIRE_GS=1`, as CI sets it. They depend on one rasteriser, so a failure may be
   Ghostscript's.
5. **pdfcpu strict mode** (optional, needs pdfcpu installed): run
   `tools/validate-pdfcpu.sh` after `cargo test`.

Both checkers have tests of their own: valid files that must pass and seeded
violations that must be reported.

PDF/UA output also goes through veraPDF's `ua2` profile (`core/tests/pdfua.rs`, `core/tests/common/verapdf.rs`), which
runs when `verapdf` is on `PATH` and fails when it is missing and `PDFGEN_REQUIRE_VERAPDF=1`, as CI sets it; the
Arlington check for those files runs without the font resources (decision 52).

Annotations and forms add Arlington models (`AnnotText`, `AnnotHighlight`, `AnnotUnderline`, `AnnotStrikeOut`,
`AnnotWidget`, the appearance, form XObject, `InteractiveForm` and field models); the checker merges a widget that is
also a field with its field model (decision 53). Their tests read the fields back with `qpdf --json` (names, types and
values) and, where `pdfcpu` is installed, compare `pdfcpu form list`; they skip the pdfcpu step with a notice when it is
missing. The annotation documents pass veraPDF's `ua2` profile, PDF/A-4 and both together; forms of check boxes and
radio buttons pass `ua2` (text fields and drop-downs are refused in PDF/UA mode, see above).

Encrypted files (`core/tests/encryption.rs`, `ffi/tests/ffi.rs`): qpdf decrypts each file of a corpus (every block type, every
field and annotation kind, metadata, PDF/UA) with the user and the owner password to the same QDF as the unencrypted file,
so every string and stream is proved to decrypt, and `qpdf --check` passes. qpdf reports revision 6, AESv3 and each of the
128 different permission combinations as set (the accessibility flag has no effect), and pdfcpu the same bits; a wrong or missing password fails; Ghostscript opens the file
with each password and draws page 1 to the same PNG as the unencrypted file. Ghostscript exits 0 when it cannot open a
file and crashes (exit 139) on some wrong passwords, also for files qpdf made, so that test checks for the PNG and not the exit
code. It skips with a notice when `gs` or `pdfcpu` is missing, and fails instead when `PDFGEN_REQUIRE_GS=1` or
`PDFGEN_REQUIRE_PDFCPU=1`. No other reader, and no PDF viewer, was tried; veraPDF is not run on encrypted files.

### Randomised input tests

`core/tests/fuzz.rs` is part of `cargo test`. It is a seeded generator, not a
coverage-guided fuzzer: it builds random documents (text with parentheses,
backslashes, control characters and non-Latin-1 characters; tables with zero
columns, too many cells and very narrow columns; raw and JPEG images; page breaks;
and NaN, infinite, zero, negative and huge sizes and widths), 10 times as many
mutated JPEG headers, and 5 times as many mutated PNG files (a random header, palette and `tRNS` chunk with
scanlines of the right length, then bytes changed or chunks dropped, repeated, swapped or retyped, with valid CRCs).
For every input `render` must not panic, must return `Ok` or
one of the documented errors, and every file it returns must pass layers 2 and 3
above. One document in 20 also goes through `qpdf --check`, except documents that
hold a header-only JPEG, which qpdf cannot decode.

The SVG generator in the same file builds random documents from the supported subset (shapes, every path command,
styles, `use`, text, opacity; every third one with values that must be rejected, such as `1e39`, `NaN`, `url(#g)` or
a bad flag) and mutates them byte by byte. `Svg::parse` must not panic or hang, a rejection must be a `BadSvg` with
a line number, and every file that renders must pass layers 2 and 3, one in 20 also `qpdf --check`.
`core/tests/svg_hostile.rs` runs with an allocator that counts bytes: a `use` bomb, deep nesting, an 8 MiB path,
a 1 MB attribute, entity expansion and huge or `NaN` numbers must each fail within a time budget and under a
memory ceiling the test sets.

The defaults (seed 1, 300 documents, 3000 JPEG mutations, 1500 PNG files) take about 12 s in a debug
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

- **Model subset:** only the Arlington models reachable from objects this
  writer emits are vendored. A new object kind fails the check until its model is
  added (`ExtGState` was, for SVG opacity; the annotation, widget, field and appearance models, for annotations and forms;
  `XObjectImageSoftMask`, for the soft mask of a PNG with transparency).
- **Arlington's own scope:** Arlington doesn't cover every prose rule in ISO
  32000-2.
- **Operator table:** written from the standard's operator summary, not checked
  line by line against the normative text.
- **pdfcpu:** its documentation calls its PDF 2.0 validation "rudimentary".
- **Rendering:** tested only for SVG, annotations and fields, whose geometry, caps, dashes, arcs, text anchors,
  blending and appearances are checked as pixels with Ghostscript (layer 4). Only Ghostscript renders them: no
  viewer, and no viewer's regenerated appearance, was tested, and no filled-in form was saved by a viewer.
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
| `aes` 0.8.4, `cbc` 0.1.2, `sha2` 0.10.9 and `getrandom` 0.3.4 (encryption), with `cipher`, `crypto-common`, `digest`, `block-buffer`, `block-padding`, `inout`, `generic-array`, `typenum`, `cpufeatures`, `cfg-if` and `libc` | MIT OR Apache-2.0 (`generic-array`: MIT); `getrandom` also needs `r-efi` (UEFI only, not built elsewhere), MIT OR Apache-2.0 OR LGPL-2.1-or-later; checked by `cargo deny` |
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
