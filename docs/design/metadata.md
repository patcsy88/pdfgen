# Design note: document metadata

Status: implemented (unreleased; written against v0.4.0 (`core/src/lib.rs`, `ffi/src/lib.rs`), shipping in the next release, planned as 0.5.0). The seven open questions are answered under "Decisions". Where the implementation chose something the first draft left open, the section says so.
Roadmap item: P1, "Metadata and document properties" (see `ROADMAP.md`). It also unblocks PDF/A (P2).

## Problem

A pdfgen file has no title, author, subject, keywords, producer, language or dates. `Writer::finish` writes a catalog (`<< /Type /Catalog /Pages 2 0 R >>`) and a trailer with `/Size`, `/Root` and `/ID`, and nothing else. A viewer shows the file name as the title; document-management systems, search indexes and PDF/A and PDF/UA validators find nothing to read.

The format is `%PDF-2.0`, and PDF 2.0 changed where metadata lives:

- The document information dictionary (the trailer's `/Info`) is deprecated in ISO 32000-2, except for `/CreationDate` and `/ModDate`. Metadata streams (XMP) are the preferred place for everything else.
- PDF/A-4 (the PDF 2.0 archival profile) requires a document-level XMP stream and allows no `/Info` in the trailer unless the catalog has `/PieceInfo`; if one is present it may hold only `/ModDate`.
- An XMP packet in a PDF is UTF-8 and stored uncompressed and unencrypted, so a tool without a PDF parser can find it by scanning for `<?xpacket`.

Sources: the PDF Association errata for ISO 32000-2 clause 14 and the Library of Congress format description of PDF/A-4 (fdd000532). The ISO text itself is paywalled and I have not read it, so the Info-to-XMP mapping in section 4 follows the HexaPDF and pdfnaut documentation (`[INFERENCE]` until checked against the standard).

Three things make this slightly more than "add a dictionary":

1. **Determinism.** `core/tests/builtin_golden.rs` pins the output byte for byte, and `/ID` is a hash of the body. A "created now" date written by default would break both and leak when a file was made.
2. **Text encoding.** Info and `/Lang` strings are PDF text strings (PDFDocEncoding or UTF-16BE with a BOM); XMP is UTF-8 XML. Both must be escaped correctly from the same input.
3. **Seven ABI sites.** A new C function means all 7 sites in `AGENTS.md` and five wrappers.

## Goals

1. A caller can set title, author, subject, keywords, creator, producer, language, creation date and modification date, per document.
2. A document that sets nothing produces byte-identical output to v0.4.0 (`builtin_golden.rs` still holds): no new objects, no new keys.
3. Output is deterministic: no default value comes from a clock, the environment or the user name.
4. The metadata is written the PDF 2.0 way (XMP stream), so a later PDF/A mode only has to add identification and drop `/Info`.
5. Invalid input (control characters, an impossible date, a huge string) is rejected when it is set, not at `render`, and the old value stays.
6. The same control exists in the Rust core, the C ABI and all five wrappers.

## Non-goals

- Reading metadata from an existing PDF. pdfgen only writes documents.
- Custom Info keys, custom XMP schemas, `xmpMM:History`, document IDs, XMP on individual pages, images or fonts.
- PDF/A identification (`pdfaid:*`), output intents, PDF/UA flags. Those belong to the PDF/A and PDF/UA items; this note only makes room for them.
- Reading the clock. A wrapper may pass `now`; the core never does.
- Encryption, and therefore `/EncryptMetadata`.

## Design

### 1. Fields

| Field | Type | Info key | XMP property |
|---|---|---|---|
| title | text | none (deprecated) | `dc:title` |
| author | text | none | `dc:creator` (one-item `rdf:Seq`) |
| subject | text | none | `dc:description` |
| keywords | text, one string | none | `pdf:Keywords` |
| creator | text: the tool that made the source | none | `xmp:CreatorTool` |
| producer | text: the library that wrote the PDF | none | `pdf:Producer` |
| language | BCP 47 tag | none; catalog `/Lang` | `dc:language` (one-item `rdf:Bag`) |
| created | timestamp | `/CreationDate` | `xmp:CreateDate` |
| modified | timestamp | `/ModDate` | `xmp:ModifyDate`, `xmp:MetadataDate` |

`modified` also sets `xmp:MetadataDate`, so the XMP date stamp is never older than `/ModDate`. ISO 32000-1 section 14.3.2 lets a newer `/ModDate` override the XMP values, and a tie goes to XMP.

No default for any field. In particular `producer` is not filled with `pdfgen 0.5.0`: the caller may set it from `pdfgen_version()` if they want it.

### 2. Validation

Checked by `Document::set_metadata`, which validates every field and replaces the whole value or fails with `Error::BadMetadata`, leaving the old metadata (the shape of `set_limits`).

- **Text fields:** not empty, at most 64 KiB of UTF-8 (a fixed constant, `MAX_METADATA_FIELD_BYTES`, a `pub const` of the crate root; the cap counts bytes, not characters). No Unicode control character (C0, DEL and C1) other than TAB, LF and CR, no U+FFFE or U+FFFF. A Rust `&str` already excludes lone surrogates. A blank string such as `" "` is a valid value.
- **Language:** `[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*`, at most 35 characters. It is checked for shape only, not against the IANA registry.
- **Timestamp:** `year` 1 to 9999, a real calendar date (leap years included), `hour` 0 to 23, `minute` and `second` 0 to 59 (no leap second), offset from -1439 to +1439 minutes. Sub-second precision does not exist: a wrapper truncates it, and says so.

An empty value is not a value. In Rust that is `None`; the C ABI maps NULL or `""` to `None`, so a caller clears a field with the same call that sets it.

### 3. Rust API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp { /* year, month, day, hour, minute, second, offset_minutes */ }

impl Timestamp {
    /// Fails with `Error::BadMetadata` for an impossible date or offset.
    pub fn new(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8, offset_minutes: i16)
        -> Result<Timestamp, Error>;
    /// `YYYY-MM-DDTHH:MM:SS` followed by `Z` or `+HH:MM` / `-HH:MM`. No fractions, no other forms.
    pub fn parse(s: &str) -> Result<Timestamp, Error>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub language: Option<String>,
    pub created: Option<Timestamp>,
    pub modified: Option<Timestamp>,
}

impl Document {
    pub fn set_metadata(&mut self, metadata: Metadata) -> Result<(), Error>;
    pub fn metadata(&self) -> &Metadata;
}
```

`Metadata` is `non_exhaustive` like `Limits`: build one from `Metadata::default()` and assign fields. `Document` gains one field, and a clone keeps its metadata. A new variant `Error::BadMetadata(String)` reports every failure above; its message starts with `bad metadata: ` and names the field. The `Timestamp` fields are private and it has no getters: a caller builds one with `new` or `parse`, compares it and hands it to `Metadata`. `parse` accepts `+00:00` and `-00:00` as the zero offset, which is written `Z`. Add getters when a caller needs them.

### 4. What `render` writes

Nothing, if `metadata` is all `None`. Otherwise the new objects are appended after the last page, so every existing object number is unchanged:

- **Info dictionary** (only if `created` or `modified` is set): `<< /CreationDate (D:20261129144526+08'00) /ModDate (...) >>`. Only the two keys PDF 2.0 does not deprecate, each only if its date is set. A zero offset is written `Z` (`D:20261129064526Z`). The trailer gains `/Info N 0 R`. It is the first new object, so N is the object number after the last page's.
- **Metadata stream** (if any field is set): `<< /Type /Metadata /Subtype /XML /Length n >>`, no filter, UTF-8; it follows the Info dictionary, or is the first new object when there is none. One `rdf:Description` with the `dc`, `xmp` and `pdf` namespaces, wrapped in `<?xpacket begin="\u{FEFF}" id="W5M0MpCehiHzreSzNTczkc9d"?>` (the BOM character U+FEFF is written inside the quotes) and `<?xpacket end="r"?>` and no padding, because pdfgen never edits a file in place. Only the properties that are set are written, in the order of the table in section 1 (title, author, subject, keywords, creator, producer, language, created, modified), and `xmp:MetadataDate` comes last, right after `xmp:ModifyDate`. Text is XML-escaped (`& < > " '` as `&amp; &lt; &gt; &quot; &apos;`), and a carriage return is written `&#13;` so XML end-of-line normalisation does not turn it into a line feed. Dates are `2026-11-29T14:45:26+08:00` or `...Z`.
- **Catalog:** `/Metadata N 0 R`, and `/Lang (en-GB)` when a language is set. The catalog stays object 1.

PDF text strings use a literal string with escapes when every character is printable ASCII, and UTF-16BE with a BOM in a hex string otherwise. PDF 2.0 also allows UTF-8 with a BOM, but older readers show those three bytes as stray characters, so the note keeps UTF-16BE. The language is validated as ASCII, so `/Lang` is always the literal form; the UTF-16BE branch is not reachable from `set_metadata` and is covered by a unit test of the helper only. The two dates are written as ASCII literal strings directly.

`/ID` is still the hash of the body, so a document with metadata gets a different `/ID` than one without, and the same input still gives the same bytes.

### 5. C ABI

One function and nine constants, following the limits pattern (a later field is one new constant and no new function):

```c
#define PDFGEN_META_TITLE    0
#define PDFGEN_META_AUTHOR   1
#define PDFGEN_META_SUBJECT  2
#define PDFGEN_META_KEYWORDS 3
#define PDFGEN_META_CREATOR  4
#define PDFGEN_META_PRODUCER 5
#define PDFGEN_META_LANGUAGE 6
#define PDFGEN_META_CREATED  7  /* ISO 8601: 2026-11-29T14:45:26+08:00 or ...Z */
#define PDFGEN_META_MODIFIED 8

int32_t pdfgen_doc_set_metadata(PdfgenDoc *doc, int32_t field, const char *value);
```

`value` is NUL-terminated UTF-8; NULL or `""` clears the field. Errors: NULL doc is `PDFGEN_ERR_NULL`; invalid UTF-8 is `PDFGEN_ERR_UTF8`; an unknown field, a rejected value or a bad date is `PDFGEN_ERR_ARG`, the old value stays and the message is in `pdfgen_last_error()`. The checks run in this order: the document, the field id, the UTF-8, then the value, so an unknown field id is `PDFGEN_ERR_ARG` even if `value` is not UTF-8. The function reads the document's current `Metadata`, changes one field and calls `set_metadata`, so every other field is revalidated and unchanged.

There is no getter. A string getter needs an ownership rule for the returned buffer, and the caller knows what it set (decision 3).

### 6. Wrappers

One setter per wrapper and a `MetadataField` enum mirroring the constants; the date fields also get a method that takes the language's own date type, so no caller formats ISO 8601 by hand.

| Wrapper | Shape (names follow each wrapper's conventions) |
|---|---|
| .NET | `enum PdfMetadataField`; `doc.SetMetadata(PdfMetadataField, string?)`, `doc.SetCreated(DateTimeOffset?)`, `doc.SetModified(DateTimeOffset?)` |
| Node.js | `MetadataField` object; `doc.setMetadata(MetadataField.Title, 'x')`, `doc.setCreated(date)` taking a `Date` (written as UTC `Z`) |
| Python | `MetadataField` `IntEnum`; `doc.set_metadata(field, value)`, `doc.set_created(dt)` taking an aware `datetime`; a naive one raises `ValueError`, because guessing a zone would make output depend on the machine |
| Java | `enum MetadataField`; `doc.setMetadata(field, String)`, `doc.setCreated(OffsetDateTime)` |
| Go | `type MetadataField int32`; `doc.SetMetadata(field, string) error`, `doc.SetCreated(time.Time) error` (the zero `time.Time` clears) |

`null` / `None` / empty clears a field. A wrapper truncates fractional seconds and says so in its docs. Rejected values come back as the wrapper's normal error for `PDFGEN_ERR_ARG`.

## Testing

- **Unchanged defaults:** `core/tests/builtin_golden.rs` and the whole existing suite pass untouched; a test also compares a document with `Metadata::default()` set to one that never called `set_metadata`, byte for byte.
- **Round trip (core):** with `lopdf`, set every field, render, parse, and read the Info dictionary, the catalog and the metadata stream back; check `/Metadata` is unfiltered and the object numbers of the existing objects did not move.
- **Exact XMP:** the packet for a fixed input is compared against a literal, so a change in namespaces or element order shows up in review.
- **Escaping and encoding:** `& < > " '` in every text field and a carriage return; a non-Latin title, an emoji (four-byte UTF-8 in the packet) and a language tag. `/Lang` is always a literal string (the language is ASCII), and the UTF-16BE form of the string helper (a surrogate pair for the emoji) is tested on the helper alone.
- **Validation:** control characters, U+FFFE, an empty string, 64 KiB and 64 KiB + 1, language shapes, `Timestamp` edges (Feb 29 in 2024, 1900 and 2000; offsets of 0, +14:00, -12:00, +23:59, +24:00; second 60), and that a failed `set_metadata` leaves the old metadata.
- **Determinism:** two renders of one document are identical; the same input in a clone gives the same bytes.
- **External checkers:** the existing `external_pdfs` test runs every test PDF through `qpdf --check` and the Arlington model; metadata tests write there, so the new objects are validated. The XMP packet is not validated by any tool in CI (decision 6).
- **C ABI:** set, clear with NULL and `""`, unknown field, invalid UTF-8, bad date, NULL doc, and the old value kept after an error.
- **Wrappers:** set text and date fields, render, and read the result back with `qpdf --json` (CI already installs qpdf); a bad value is rejected; a naive Python datetime raises.
- **Docs:** README section, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S1 | Core: `Timestamp`, `Metadata`, `set_metadata`, `metadata`, `Error::BadMetadata`, the Info, XMP and catalog writers, tests | Core tests pass, defaults byte-identical, round trip passes `qpdf --check` and Arlington |
| S2 | C ABI, header, `abi-check.py`, five wrappers, wrapper tests | `abi-check.py` and every wrapper suite pass |
| S3 | README section, roadmap, decision log | Docs match behaviour |

S1 and S2 land together (`AGENTS.md`: public core API changes need every wrapper updated in the same change). It adds a public `Error` variant and public types, so it is a minor release: 0.5.0.

## Risks

- **Readers that only read Info.** With the PDF 2.0 layout, a tool that ignores XMP shows no title, author or keywords. Modern viewers read XMP; older command-line tools and some indexers do not `[INFERENCE: not tested against any viewer]`. Decision 1 accepts this.
- **Two stores that disagree.** Both are generated from one `Metadata`, so they cannot disagree inside a pdfgen file.
- **XML validity.** pdfgen has no XML library and no dependency may be added casually (`deny.toml`). The writer is a few lines of string building with escaping; the tests above and a literal comparison have to carry correctness.
- **A new `Error` variant** breaks exhaustive `match` on `Error`, as `BadFont` and `BadLimit` did.
- **Privacy.** Nothing is written unless the caller sets it, and nothing comes from the environment, so no author name or timestamp leaks by default.
- **PDF/A later.** PDF/A-4 allows `/Info` only with `/ModDate`, and only with a `/PieceInfo`. This design writes `/CreationDate` as well, so a PDF/A mode will have to drop the Info dictionary. That is one `if`, but it is a known later change.

## Decisions

Each was an open question in the first draft; the choice was "go with the proposal" for all seven.

1. **Info dictionary: dates only.** `/CreationDate` and `/ModDate` are the two keys PDF 2.0 does not deprecate and old tools read them. Everything else is XMP only. Rejected: no `/Info` at all (already PDF/A-4-clean, but loses dates in old tools), and all keys (duplicates XMP, contradicts the deprecation, conflicts with PDF/A-4).
2. **`language` is included now.** It is a catalog `/Lang` and `dc:language`; PDF/UA needs it later and it costs almost nothing here.
3. **No getter in the C ABI.** The Rust API has `Document::metadata()`. A wrapper getter needs a string-out convention that does not exist yet; add one when a caller needs it.
4. **A fixed 64 KiB cap per text field, not a `Limits` field.** It bounds the packet at about 2 MB when every character is escaped to `&amp;` (up to about 2.4 MB with `'` or `"`, which become six bytes). A configurable cap would add a `Limit` id and a ceiling for no known caller.
5. **`Timestamp` is a core type.** It validates once and gives Rust callers a checked value; the C ABI still takes an ISO 8601 string and parses it with `Timestamp::parse`.
6. **No XMP validator in CI for now.** `qpdf` and Arlington do not read XMP, and `exiftool` or `xmllint` are not installed by the workflow. The exact-packet literal and the escaping tests carry correctness. Revisit if an XMP bug is ever found.
7. **0.5.0 ships alone.** Metadata and headers/footers share no code, and a smaller release is easier to review and to revert.
