# Design note: annotations and interactive forms

Status: implemented, unreleased (after v0.7.0) (written against v0.7.0; it assumes the SVG, PDF/A and PDF/UA work of the other notes has landed). The owner approved the proposals in "Decisions" in advance ("I accept your recommendations along the way").
Roadmap item: P2, "Annotations and interactive forms" (see `ROADMAP.md`). It reuses the link annotation of `docs/design/links-bookmarks.md`.

Addendum, implemented, unreleased (after v0.8.3): the list box, the push button and the unsigned signature field, which the first version left out. They are described in "Addendum: list box, push button and signature field" below; where the sections above say "no actions", "no push buttons", "no list boxes" or "no signature fields", the addendum supersedes them.

## Problem

pdfgen writes one annotation kind, the invisible link. A reviewer cannot be given a highlighted passage or a margin note, and a document cannot hold a fillable form. Facts about the code (`core/src/lib.rs`):

- Links are recorded per text line as `Quad`s while `Layout::text` runs, grouped per (link, page) in `finish`, and written as annotation objects numbered after the XMP stream, listed in each page's `/Annots` (v0.7.0). The text-markup annotations of this note need exactly the same quads.
- There is no AcroForm, no widget, no appearance stream and no form XObject. A page's resources are fonts and image XObjects (plus `ExtGState` once SVG lands).
- Page content, image data and font files are counted against `max_content_bytes`; links and bookmarks add `nav_bytes` (v0.7.0).
- The four built-in faces are on every page as `/F1`..`/F4`, with `/Widths` and a `FontDescriptor`, so a form can use Helvetica without a new font object.
- `Block::Image`/SVG blocks are placed at x = 50 with the width given and an 8 pt gap after (`Layout::image`).

## Goals

1. **Text-markup annotations** on the last text block: highlight, underline, strike-out. **Note annotation** (a sticky note with text) at the top of the last text or image block.
2. **Form fields as flow blocks:** single-line and multi-line text fields, check boxes, radio-button groups, drop-down (combo) lists. Each has a fixed size and sits in the flow like an image.
3. Every annotation and widget has an **appearance stream**, so the file looks right in any viewer without regenerating it, and Ghostscript can render it for pixel tests.
4. A file with a form is a valid fillable form: the `AcroForm` dictionary, a field tree, `/DA`, `/DR`, and values the viewer can edit and save.
5. A document with no annotation and no field renders byte-identical to the previous release.
6. The same control exists in the Rust core, the C ABI and all five wrappers.
7. Forms and annotations work with PDF/UA (tagged `Form` and `Annot` elements, tooltips) and annotations work with PDF/A.

## Non-goals

- Actions of every kind: no JavaScript, no submit, reset or import buttons, no field calculation or format scripts, no `/AA`. A form is filled and saved by the viewer. (The security review is simple because there is no code.) *Superseded in part by the addendum: a push button may submit, reset or open a link; scripts, import and calculation stay out.*
- Digital signatures and signature fields, XFA, FDF/XFDF import and export, push buttons, list boxes (multi-select), file-select fields, rich text, comb fields, password fields. *The addendum adds list boxes, push buttons and unsigned signature fields; signing itself, XFA, FDF/XFDF, file-select, rich text, comb and password fields stay out.*
- Field appearance beyond one fixed style (1 pt black border, white background, 12 pt Helvetica at most); no caller colour or font choice, no `/MK` options. The same for annotation colours (fixed: yellow highlight, red underline and strike-out, yellow note).
- Free-text, ink, shape (square, circle, line), stamp, file-attachment and popup annotations; replies; annotations on tables or SVG.
- A text field with non-WinAnsi values: the value is stored in full (`/V` as a PDF text string), but the appearance stream draws it with Helvetica, so characters outside WinAnsi appear as `?` there and are correct once the viewer regenerates the field. The README says so.
- Fields side by side or inline with text: a field is a block; labels are ordinary text blocks above it.
- Forms in PDF/A mode: refused (decision 5).

## Design

### 1. Annotations on the last block

```rust
#[non_exhaustive] pub enum AnnotKind { Highlight, Underline, StrikeOut, Note }
impl Document {
    /// Annotates the most recently added block. `contents` is the annotation's text (1 to 4096 bytes).
    pub fn annotate_last(&mut self, kind: AnnotKind, contents: &str) -> Result<(), Error>;
}
```

- Highlight, Underline and StrikeOut apply to a `Text`/`FontText` block and use the line quads recorded for links, so a three-line paragraph gets one annotation per page with three quads. They may be combined with a link on the same block.
- Note applies to a text, image or SVG block; its rectangle is 20 x 20 pt at the left of the block's top edge, `x = MARGIN - 25`, inside the margin, so it never covers content.
- A block may carry several annotations (at most 8; one per kind). Any other block kind, no block, or an invalid text fails with `Error::BadAnnotation(String)` and leaves the document unchanged, as `link_last` does. Annotations are stored in a side list `(block index, kind, contents)`, like links.

Each annotation writes `/Type /Annot /Subtype /Highlight|/Underline|/StrikeOut|/Text`, `/Rect`, `/QuadPoints` (markup), `/Contents`, `/C` (the fixed colour), `/F 4`, `/Name /Note` (note) and `/AP << /N stream >>`. The stream is a form XObject (`/Subtype /Form`, `/BBox` equal to the `Rect`, `/Resources` only if it needs `/GS` for the highlight's `/BM /Multiply`): a filled quad per line for a highlight, a 1 pt line at the baseline of each quad for underline and at mid-height for strike-out, and a small paper-and-fold icon for a note. `/M` is not written (no value comes from the clock).

### 2. Fields as blocks

```rust
pub enum Block { /* ... */ Field(Field) }
#[non_exhaustive]
pub enum FieldKind {
    Text { value: String, multiline: bool },
    Checkbox { checked: bool },
    Radio { group: String, export: String, selected: bool },
    Dropdown { options: Vec<String>, selected: Option<usize> },
}
pub struct Field { pub name: String, pub kind: FieldKind, pub width: f32, pub height: f32,
                   pub tooltip: Option<String>, pub required: bool, pub read_only: bool }
impl Document { pub fn add_field(&mut self, field: Field) -> &mut Self; }
```

Rules, checked at `render` (like sizes): `name` is 1 to 128 bytes of printable ASCII without `.` (the hierarchy separator), unique in the document, except that radio buttons share their `group`, which is the field name and unique among all names; `export` 1 to 64 printable ASCII bytes, no `/`... unique within its group; a group has at most 64 buttons and at most one `selected`; a text `value` at most 64 KiB, no control character but TAB, LF and CR (LF only if `multiline`); a drop-down has 1 to 256 options of 1 to 256 bytes each and `selected` in range; `tooltip` 1 to 256 bytes; `width` 8 to 495 pt and `height` 8 to 700 pt (check boxes and radio buttons: a square of that side, 8 to 100 pt); a field wider than the text area is an error, not scaled (a form control cannot shrink silently). Failure is `Error::BadField(String)`.

Layout: the field is placed at x = `MARGIN`, moved to a new page if it does not fit, with an 8 pt gap after, exactly as `Layout::image`; anchors, bookmarks and `link_last` on a field are not supported (`link_last` says "the last block is not text or an image").

### 3. What `render` writes for forms

- Catalog: `/AcroForm << /Fields [...] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv F1ref >> >> >>`; `/Helv` is the existing Helvetica font object (object 3), so no font object is added.
- A text field: one widget that is also the field (`/FT /Tx /T (name) /V (value) /DA (/Helv 12 Tf 0 g) /Ff flags /Rect /P /F 4 /TU /AP << /N form >>`). Flags: read-only bit 1, required bit 2, multiline bit 13. The font size is `min(12, height - 4)`, fixed in the appearance; a multi-line value is wrapped by the same `wrap` as text, clipped to the box.
- A check box: `/FT /Btn`, `/V /Yes` or `/Off`, `/AS` the same, `/AP << /N << /Yes s1 /Off s2 >> >>` where `/Off` is the empty box and `/Yes` adds a check drawn as a path (no ZapfDingbats needed).
- A radio group: a parent field `/FT /Btn /Ff (radio, no-toggle-to-off) /T (group) /V /export /Kids [...]` and one widget per button with `/Parent`, `/AP << /N << /export s1 /Off s2 >> >>`, `/AS`; the circle and dot are paths.
- A drop-down: `/FT /Ch /Ff combo /Opt [...] /V (selected) /DA`, the appearance shows the selected option and a down arrow.
- All of them: `/Type /Annot /Subtype /Widget`, listed in the page's `/Annots` beside links, border and background drawn in the appearance stream, not with `/MK`.
- New objects (appearance streams, widgets, parent fields, the AcroForm dictionary) take ids after those of v0.7.0 and of the earlier notes; a document without fields is byte-identical. Fields are charged to `nav_bytes` (a fixed 256 bytes plus the appearance and string lengths as written), so `max_content_bytes` bounds a form.

### 4. Interaction with PDF/UA and PDF/A

- **PDF/UA:** a widget needs a tooltip (`/TU`) and a tagged `Form` structure element containing an object reference to the widget (`/StructParent` on the widget, `/ParentTree` entry); in PDF/UA mode `render` fails with `BadPdfUa` for a field with no `tooltip`. A note or markup annotation is an `Annot` element holding an object reference; highlights, underlines and strike-outs are not content, so they sit beside the paragraph they mark in reading order.
- **PDF/A:** annotations carry `/F 4` and an appearance stream, which PDF/A-4 demands; a document with a field fails `BadPdfa` ("a form field uses the built-in Helvetica, which cannot be embedded", decision 5).

### 5. C ABI

```c
#define PDFGEN_ANNOT_HIGHLIGHT 0   /* UNDERLINE 1, STRIKEOUT 2, NOTE 3 */
int32_t pdfgen_doc_annotate_last(PdfgenDoc *doc, int32_t kind, const char *contents);

#define PDFGEN_FIELD_FLAG_REQUIRED  1
#define PDFGEN_FIELD_FLAG_READONLY  2
#define PDFGEN_FIELD_FLAG_MULTILINE 4   /* text fields only */
int32_t pdfgen_doc_add_text_field(PdfgenDoc *doc, const char *name, const char *value, float width_pt, float height_pt, int32_t flags, const char *tooltip);
int32_t pdfgen_doc_add_checkbox(PdfgenDoc *doc, const char *name, int32_t checked, float size_pt, int32_t flags, const char *tooltip);
int32_t pdfgen_doc_add_radio(PdfgenDoc *doc, const char *group, const char *export_value, int32_t selected, float size_pt, int32_t flags, const char *tooltip);
int32_t pdfgen_doc_add_dropdown(PdfgenDoc *doc, const char *name, const char *const *options, size_t n, int32_t selected, float width_pt, float height_pt, int32_t flags, const char *tooltip);
```

`value`, `tooltip` NULL means none; `selected` -1 means none; a rejected annotation is `PDFGEN_ERR_ARG` with the document unchanged; field rules are checked by `pdfgen_doc_render` (`PDFGEN_ERR_CORE`), as sizes are, except the size and flag arguments, which are checked at once (`PDFGEN_ERR_ARG`). NULL and UTF-8 errors as everywhere. Seven ABI sites change for the five functions.

### 6. Wrappers

`AnnotateLast(AnnotKind, string)`, `AddTextField(...)`, `AddCheckbox(...)`, `AddRadio(...)`, `AddDropdown(...)` in .NET, with an options record for `required`, `readOnly`, `multiline` and `tooltip`; the same names in each wrapper's casing, taking the wrapper's idiomatic options object (a keyword-argument set in Python, an options object in Node.js, a small builder or overloads in Java, a struct in Go).

## Addendum: list box, push button and signature field

### What is added

```rust
pub enum FieldKind {
    /* ... the four kinds above ... */
    ListBox { options: Vec<String>, selected: Vec<usize>, multi_select: bool },
    PushButton { caption: String, action: ButtonAction },
    Signature,
}
#[non_exhaustive]
pub enum ButtonAction { None, Submit { url: String }, Reset, Uri { uri: String } }
```

- **List box.** A scrolling choice list. The options follow the drop-down rules (1 to 256 options of 1 to 256 bytes, none repeated). `selected` holds indexes in range and without repeats; without `multi_select` it holds at most one. It writes `/FT /Ch` without the combo flag, the multi-select flag (bit 22) when `multi_select`, `/Opt`, the chosen options as `/V` (an array when multi-select) and their indexes, ascending, as `/I`. The appearance shows as many options from the first as the height fits (12 pt type, 14 pt rows), the chosen ones highlighted.
- **Push button.** A caption (1 to 128 bytes, `MAX_CAPTION_BYTES`, no control character, not blank) drawn in Helvetica on a grey bevelled box, and an action: `None`; `Submit { url }`, a `SubmitForm` action with the address as a URL file specification and HTML form encoding, `http` or `https` only; `Reset`, a `ResetForm` action; `Uri { uri }`, a `URI` action checked exactly like `Link::Uri` (1 to 2048 printable ASCII bytes with a scheme; `http`, `https`, `mailto`). A bad caption or address is `Error::BadField` at `render`.
- **Signature field.** An unsigned placeholder: `/FT /Sig`, a dashed grey outline as its appearance, no value and no `/SigFlags`. The library never signs; a viewer or an external tool (Acrobat, pyHanko, LibreOffice) fills it in.
- Size rule: any field but a check box or radio button is 8 to 495 pt wide and 8 to 700 pt high. Tooltip, name, flags and layout are those of the other fields. Content cap: a list box 64 bytes plus three times each option and 12 per selected index, a push button 192 bytes plus twice its caption and, with an address, 64 plus twice the address, on top of the 256 bytes and appearance stream of every field.

### Actions

The first version wrote no action at all, which made the security review a matter of "there is no code". The push button is the one place an action is written, and the rule that keeps the review small is that the set of actions is closed and typed: `ButtonAction` is a Rust enum, the C ABI takes an id from four, and no API takes a `/S` name or a dictionary, so `/S /JavaScript`, `/Launch`, `/ImportData` and the others cannot be produced. `/AA` stays unwritten. A submit address is limited to `http` and `https`, a URI action to the link schemes; both go through `check_uri`.

### PDF/UA and PDF/A

- PDF/A: every field, as before, is refused.
- PDF/UA: a text field, a drop-down, a list box and a push button are refused, because their text is drawn in the unembedded Helvetica; a check box, a radio button and a signature field (no text) are allowed and need a tooltip.

### C ABI and wrappers

```c
#define PDFGEN_FIELD_FLAG_MULTISELECT 8   /* list boxes only */
#define PDFGEN_BUTTON_NONE 0   /* SUBMIT 1, RESET 2, URI 3 */
int32_t pdfgen_doc_add_listbox(PdfgenDoc *doc, const char *name, const char *const *options, size_t n, const int32_t *selected, size_t n_selected, float width_pt, float height_pt, int32_t flags, const char *tooltip);
int32_t pdfgen_doc_add_push_button(PdfgenDoc *doc, const char *name, const char *caption, int32_t action, const char *target, float width_pt, float height_pt, int32_t flags, const char *tooltip);
int32_t pdfgen_doc_add_signature_field(PdfgenDoc *doc, const char *name, float width_pt, float height_pt, int32_t flags, const char *tooltip);
```

- `selected` is NULL only when `n_selected` is 0; a negative index is `PDFGEN_ERR_ARG`; an index past the options, a repeated index and several indexes without `MULTISELECT` are found by `pdfgen_doc_render`.
- `target` must be NULL for `NONE` and `RESET` (`PDFGEN_ERR_ARG` otherwise) and not NULL for `SUBMIT` and `URI` (`PDFGEN_ERR_NULL`, not `ERR_ARG`: a missing required pointer). An unknown action id is `PDFGEN_ERR_ARG`. `MULTISELECT` on any other field and `MULTILINE` on a list box are `PDFGEN_ERR_ARG`.
- `abi-check.py` gained the `BUTTON` constant family and the `ButtonAction` / `PdfButtonAction` enum blocks. All seven ABI sites changed for the three functions.
- Each wrapper has `AddListbox` / `addListBox` / `add_listbox`, `AddPushButton` and `AddSignatureField` in its casing, a `ButtonAction` enum (`PdfButtonAction` in .NET) and a multi-select option; the defaults are 200 by 80 pt, 120 by 24 pt and 200 by 50 pt. They pass a missing target through as the `-1` of the C ABI.
- The same change grew the built-in faces from four to twelve (`Font::ALL`), so `pdfgen.h` and every wrapper's font enum list codes 0 to 11 and `pdfgen_doc_add_font` codes start at 12.

### Testing

Structure of each field from the file (`lopdf`: `/Ff`, `/Opt`, `/V`, `/I`, the action dictionaries, `/FT /Sig` and no `/SigFlags`), every rule above including the bounds and the scheme check, the PDF/UA and PDF/A outcomes, and per wrapper a render that `qpdf` accepts plus the argument errors.

### Decisions

9. **The push button's actions are a closed typed set** (submit, reset, URI); no script, import or launch action can be made.
10. **A signature field is a placeholder only;** signing is left to external tools, and no `/SigFlags` is written.
11. **A missing push-button target is `PDFGEN_ERR_NULL`,** like any other missing required pointer, rather than `PDFGEN_ERR_ARG`.

## Testing

- **Unchanged defaults:** `builtin_golden.rs` and the suite pass untouched; no `/AcroForm`, widget or appearance in a document without them.
- **Structure from the file (`lopdf`):** each annotation kind's keys, quads per line and per page, the note's rectangle in the margin, the AcroForm's `/Fields` and `/DR`, a radio group's parent and kids, flags for required, read-only and multiline, `/AS` and the appearance state names, `/V` as a PDF text string (ASCII literal and UTF-16BE), the widget's `/P` and listing in `/Annots`.
- **Validation:** every rule of section 2 (names, `.`, duplicates, two selected radios, option and size bounds, LF in a single-line value, 64 KiB and 64 KiB + 1); `annotate_last` on the wrong block kinds and past 8; clone keeps annotations and fields.
- **Pixels (Ghostscript):** a highlight tints the pixels under its quads and not above them; an underline and a strike-out draw at the expected row; a checked and an unchecked box differ at the centre pixel; a radio dot; a text field's border and its text pixels inside the box; a drop-down's arrow; the note icon at the left margin.
- **Round trip:** `qpdf --json` reads the fields back (names and values); `pdfcpu` form listing agrees where installed.
- **Limits:** a small `max_content_bytes` fails with `TooLarge` while writing fields; 1000 fields in a 10 000-page document stay bounded.
- **Arlington and qpdf:** every test PDF passes both, which needs the models of decision 3.
- **PDF/UA and PDF/A:** a tagged form validates with veraPDF; a document with a field in PDF/A mode is refused; markup annotations validate under PDF/A-4.
- **ABI and wrappers:** each function's errors and bad flags and sizes; each wrapper renders a form and reads the field names back from the bytes.
- **Docs:** README section, ROADMAP row, decision log.

## Delivery slices

| Slice | Scope | Acceptance |
|---|---|---|
| S0 | Vendor the Arlington models for `AcroForm`, `Annot*`, field and appearance dictionaries, form XObjects (decision 3) | `external_pdfs` accepts annotation and form files |
| S1a | `AnnotKind`, `annotate_last`, `Error::BadAnnotation`, appearance streams, tests | annotation tests pass, defaults byte-identical |
| S1b | `Field`, `Block::Field`, `add_field`, `Error::BadField`, layout, widgets, AcroForm, tests | form tests pass |
| S1c | PDF/UA and PDF/A interaction | veraPDF clean |
| S2 | C ABI (five functions), header, `abi-check.py`, five wrappers, tests | `abi-check.py` and every wrapper suite pass |
| S3 | README, roadmap, decision log | Docs match behaviour |

Minor release: 0.11.0.

## Risks

- **Appearance streams are where viewers differ.** The fixed, simple style and the Ghostscript pixel tests are the guard; a viewer that regenerates appearances may look different once a field is edited.
- **Many Arlington models** are needed (widgets and their fields, appearance dictionaries, form XObjects); a model that the checker cannot evaluate is fixed in the checker, as for links.
- **No actions** means no submit button: a form cannot send itself anywhere; the caller's user saves the file. That is a feature for security and a limit for workflows.
- **Non-WinAnsi values** draw as `?` in the generated appearance.
- **A new `Error` pair and a `Block` variant** break exhaustive `match`, as before.

## Decisions

1. **Annotations attach to the last block** (`annotate_last`), like links, rather than new `Block` variants.
2. **Fields are blocks** in the flow, sized by the caller; no absolute positioning.
3. **Vendor the Arlington models, with approval given in advance.**
4. **No actions or scripts of any kind.**
5. **Forms are refused in PDF/A mode** (the Helvetica of the appearance cannot be embedded), rather than embedding an added font into every appearance.
6. **Fixed styles and colours.**
7. **Radio groups are made of one `add_radio` per button, joined by the group name.**
8. **0.11.0, alone.**
