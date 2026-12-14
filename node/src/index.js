// Node.js wrapper over the pdfgen C ABI, mirroring the .NET wrapper (dotnet/PdfGen).
import { writeFileSync } from 'node:fs';
import { OK, copyBytes, copyText, n } from './native.js';

/** The twelve built-in faces. Values match the C ABI font codes. */
export const Font = Object.freeze({
  Helvetica: 0,
  HelveticaBold: 1,
  Courier: 2,
  CourierBold: 3,
  HelveticaOblique: 4,
  HelveticaBoldOblique: 5,
  CourierOblique: 6,
  CourierBoldOblique: 7,
  TimesRoman: 8,
  TimesBold: 9,
  TimesItalic: 10,
  TimesBoldItalic: 11,
});

/** Per-document limits for `PdfDocument.setLimit` / `getLimit`. Values match the C ABI limit ids. */
export const Limit = Object.freeze({
  /** Pages in the rendered document: 1 to 10000 (default 10000). */
  Pages: 0,
  /** Document-wide total of bytes of page content, image data and font files used: 1 to 268435456. */
  ContentBytes: 1,
  /** Table columns: 1 to 256. */
  Columns: 2,
  /** Custom fonts added with `addFont`: 0 to 64. */
  Fonts: 3,
  /** Bytes of one font file passed to `addFont`: 1 to 16777216. */
  FontFileBytes: 4,
});

/**
 * Document metadata fields for `PdfDocument.setMetadata`. Values match the C ABI `PDFGEN_META_*` ids.
 * `Created` and `Modified` take an ISO 8601 string (see `setMetadata`); `setCreated` / `setModified` take a `Date`.
 */
export const MetadataField = Object.freeze({
  Title: 0,
  Author: 1,
  Subject: 2,
  Keywords: 3,
  /** The tool that made the source document. */
  Creator: 4,
  /** The library that wrote the PDF. Nothing is filled in by default. */
  Producer: 5,
  /** A BCP 47 language tag such as `en-GB`. */
  Language: 6,
  Created: 7,
  Modified: 8,
});

/**
 * Header and footer text slots for `PdfDocument.setPageText`. Values match the C ABI `PDFGEN_SLOT_*` ids. A header
 * text has its baseline 30 pt from the top edge and a footer text 30 pt from the bottom edge; left text starts at
 * x = 50, right text ends at x = 545 and centre text is centred on the page.
 */
export const PageSlot = Object.freeze({
  HeaderLeft: 0,
  HeaderCenter: 1,
  HeaderRight: 2,
  FooterLeft: 3,
  FooterCenter: 4,
  FooterRight: 5,
});

/** The header and footer bands for `PdfDocument.setPageBandStyle`. Values match the C ABI `PDFGEN_BAND_*` ids. */
export const Band = Object.freeze({
  Header: 0,
  Footer: 1,
});

/** The PDF/A levels for `PdfDocument.setPdfa`. Values match the C ABI `PDFGEN_PDFA_*` ids. */
export const PdfaLevel = Object.freeze({
  /** An ordinary PDF 2.0 file (the default). */
  Off: 0,
  /** PDF/A-4 (ISO 19005-4), base level. */
  A4: 4,
});

/** The PDF/UA levels for `PdfDocument.setPdfUa`. Values match the C ABI `PDFGEN_PDFUA_*` ids. */
export const PdfUaLevel = Object.freeze({
  /** An ordinary PDF 2.0 file (the default). */
  Off: 0,
  /** PDF/UA-2 (ISO 14289-2), a tagged file. */
  Ua2: 2,
});

/**
 * The permission flags for `PdfDocument.setEncryption`, added together with `|` (`Permission.Print | Permission.Copy`).
 * Values match the C ABI `PDFGEN_PERM_*` ids; each is a bit of the `/P` entry of the file. They bind a reader that
 * opened the file with the user password, and only if that reader honours them (see `setEncryption`).
 */
export const Permission = Object.freeze({
  /** Print (at low resolution unless `PrintHq` is set too). */
  Print: 1,
  /** Change the content. */
  Modify: 2,
  /** Copy or extract text and graphics. */
  Copy: 4,
  /** Add or change annotations. */
  Annotate: 8,
  /** Fill in form fields. */
  FillForms: 16,
  /** Extract text for assistive technology. No effect: PDF 2.0 deprecates the bit and requires writers to set it, so it is always granted. */
  Accessibility: 32,
  /** Insert, rotate or delete pages. */
  Assemble: 64,
  /** Print a faithful copy (with `Print`). */
  PrintHq: 128,
  /** Every flag (the default of `setEncryption`). */
  All: 255,
});

/** The actions of a push button for `PdfDocument.addPushButton`. Values match the C ABI `PDFGEN_BUTTON_*` ids. */
export const ButtonAction = Object.freeze({
  /** No action. */
  None: 0,
  /** Submit the form to the button's target URL. */
  Submit: 1,
  /** Reset the form fields. */
  Reset: 2,
  /** Open the button's target URI. */
  Uri: 3,
});

/** The annotation kinds for `PdfDocument.annotateLast`. Values match the C ABI `PDFGEN_ANNOT_*` ids. */
export const AnnotKind = Object.freeze({
  /** A yellow highlight over each line of a text block. */
  Highlight: 0,
  /** A red line under each line of a text block. */
  Underline: 1,
  /** A red line through each line of a text block. */
  StrikeOut: 2,
  /** A sticky note in the left margin, on a text, image or SVG block. */
  Note: 3,
});

const FIELD_REQUIRED = 1;
const FIELD_READONLY = 2;
const FIELD_MULTILINE = 4;
const FIELD_MULTISELECT = 8;

const pad = (v, width) => String(v).padStart(width, '0');

/** Raised when the native library reports an error. `code` is the negative PDFGEN_ERR_* value. */
export class PdfError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'PdfError';
    this.code = code;
  }
}

const ERR_ARG = -3;
const ERR_CORE = -4;

const lastError = () => n.pdfgen_last_error() ?? '';

function check(rc) {
  if (rc !== OK) throw new PdfError(rc, lastError());
}

/**
 * Runs a reader that returns a text as a buffer and returns the text, or `null` if it is unset (NULL, 0: a normal
 * result, not an error). `call` is given the two out arrays. A buffer that came back is copied into a string, then
 * released once with the `len` the call returned, whatever the copy does; `len` counts the NUL that ends the text.
 */
function readText(call) {
  const outData = [null];
  const outLen = [0];
  check(call(outData, outLen));
  const [data] = outData;
  const [len] = outLen;
  try {
    return data === null ? null : copyText(data, Number(len) - 1);
  } finally {
    n.pdfgen_buffer_free(data, len);
  }
}

function requireString(value, name) {
  if (typeof value !== 'string') throw new TypeError(`${name} must be a string`);
  if (value.includes('\0')) throw new TypeError(`${name} must not contain a NUL character`);
  return value;
}

function requireCells(cells) {
  if (!Array.isArray(cells)) throw new TypeError('cells must be an array of strings');
  // One read of each element, into an array of this module's own. A getter, a Proxy or a subclass could answer
  // differently when the native call reads the array again, or run caller code then.
  const length = cells.length;
  const copy = [];
  for (let i = 0; i < length; i++) copy.push(requireString(cells[i], `cells[${i}]`));
  return copy;
}

function optionalString(value, name) {
  return value === null || value === undefined ? null : requireString(value, name);
}

const ENCRYPT_OFF = 0;
const ENCRYPT_AES256 = 1;

/**
 * A password: a string, or `null` or `undefined` for none (the same as ''). The library reads it as a C string, which
 * ends at a NUL (refused by `requireString`: `ab\0cd` would become the weaker password `ab`), and as UTF-8, which has no
 * form for a lone surrogate: it would become U+FFFD, a different password than the one the caller typed.
 */
function optionalPassword(value, name) {
  const text = optionalString(value, name);
  if (text !== null && !text.isWellFormed()) throw new TypeError(`${name} must not contain a lone surrogate`);
  return text;
}

/**
 * The flags and tooltip of a field options object. `multiline` and `multiSelect` are passed on: the library refuses
 * them outside a text field and a list box.
 */
function fieldOptions(options) {
  if (options === null || typeof options !== 'object') throw new TypeError('options must be an object');
  let flags = 0;
  for (const [k, bit] of [['required', FIELD_REQUIRED], ['readOnly', FIELD_READONLY], ['multiline', FIELD_MULTILINE], ['multiSelect', FIELD_MULTISELECT]]) {
    const v = options[k]; // read once: a getter could answer differently a second time
    if (v !== undefined && typeof v !== 'boolean') throw new TypeError(`${k} must be a boolean`);
    if (v) flags |= bit;
  }
  return { flags, tooltip: optionalString(options.tooltip, 'tooltip') };
}

function requireNonNegativeInt(value, name) {
  if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) {
    throw new RangeError(`${name} must be an integer from 0 to 4294967295`);
  }
  return value;
}

function requireInt32(value, name) {
  if (!Number.isInteger(value) || value < -0x80000000 || value > 0x7fffffff) {
    throw new RangeError(`${name} must be a 32-bit integer`);
  }
  return value;
}

function requireSize(value, name) {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${name} must be a non-negative integer no greater than ${Number.MAX_SAFE_INTEGER}`);
  }
  return value;
}

// `length` of a typed array as the engine stores it. A subclass can override the `length` property, and the
// native side is given this count together with a pointer to the real storage, so the property cannot be used.
const typedArrayLength = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'length').get;

// `Date.prototype.getTime` as the engine has it: it reads the time of a real `Date` and throws for anything else,
// and runs no caller code, which a method of a `Date` subclass or a Proxy could.
const dateTime = Date.prototype.getTime;

// Frees native objects that were never disposed explicitly.
const docs = new FinalizationRegistry((h) => n.pdfgen_doc_free(h));
const tables = new FinalizationRegistry((h) => n.pdfgen_table_free(h));

// What `PdfDocument` needs from a `PdfTable` and a `CustomFont`, set by their classes below. `#x in value` is true
// only for an object the class made itself, so a forged one (`Object.create(PdfTable.prototype)`, a Proxy, a subclass
// that overrides a getter) is refused, and reading a private field runs no caller code. A call that took the handle
// from a public getter could be made to run a getter that disposes the document first.
let isTable;
let tableHandle;
let customFontOf;

/** A table under construction. Call `dispose()` after adding it to a document. */
export class PdfTable {
  #handle;

  static {
    isTable = (value) => typeof value === 'object' && value !== null && #handle in value;
    tableHandle = (table) => {
      if (table.#handle === null) throw new Error('PdfTable is disposed');
      return table.#handle;
    };
  }

  /** @param {number[]} columnWidths widths in points @param {number} [fontSize] */
  constructor(columnWidths, fontSize = 10) {
    if (!Array.isArray(columnWidths)) throw new TypeError('columnWidths must be an array of numbers');
    const widths = Float32Array.from(columnWidths);
    // The count is the length of the array the native side reads, not columnWidths.length: an Array subclass
    // can iterate fewer values than it reports, and the native side would read past the typed array.
    const handle = n.pdfgen_table_new(widths, widths.length, fontSize);
    if (handle === null) throw new PdfError(ERR_ARG, lastError());
    this.#handle = handle;
    tables.register(this, handle, this);
  }

  get handle() {
    if (this.#handle === null) throw new Error('PdfTable is disposed');
    return this.#handle;
  }

  setHeader(...cells) {
    tableHandle(this); // a disposed table is reported before a bad cell
    const c = requireCells(cells);
    check(n.pdfgen_table_set_header(tableHandle(this), c, c.length));
    return this;
  }

  addRow(...cells) {
    tableHandle(this);
    const c = requireCells(cells);
    check(n.pdfgen_table_add_row(tableHandle(this), c, c.length));
    return this;
  }

  dispose() {
    const h = this.#handle;
    if (h === null) return;
    this.#handle = null;
    tables.unregister(this);
    n.pdfgen_table_free(h);
  }

  [Symbol.dispose]() {
    this.dispose();
  }
}

const fontToken = Symbol('CustomFont');

/**
 * A TrueType font added to one document with `PdfDocument.addFont`. It is valid for that document only;
 * `addText` on any other document rejects it. Not constructible directly.
 */
export class CustomFont {
  #document;
  #code;

  static {
    // `[document, code]` of a font this class made, else `null`.
    customFontOf = (value) => (typeof value === 'object' && value !== null && #code in value ? [value.#document, value.#code] : null);
  }

  constructor(token, document, code) {
    if (token !== fontToken) throw new TypeError('CustomFont is created by PdfDocument.addFont');
    this.#document = document;
    this.#code = code;
  }

  /** The document that owns this font. */
  get document() {
    return this.#document;
  }

  /** The font code of the C ABI (12 or more). */
  get code() {
    return this.#code;
  }
}

/**
 * The font code `font` stands for in a call on `doc`: the code of a `CustomFont` of that document, or a `Font` value
 * as it is (the library checks it). A `CustomFont` of another document throws a TypeError.
 */
function fontCode(font, doc) {
  const custom = customFontOf(font);
  if (custom === null) return font;
  if (custom[0] !== doc) throw new TypeError('font belongs to a different PdfDocument');
  return custom[1];
}

// The first code of a font added with `addFont`; the codes below it are the `Font` values.
const FIRST_CUSTOM_FONT = 12;

/**
 * A font argument that is not a `CustomFont` must be an integer: a `Font` value, or a code the library checks. A
 * fraction is refused here, since the native call would cut it to the integer below and use another font.
 */
function requireFontCode(code) {
  if (typeof code !== 'number') throw new TypeError('font must be a Font value or a CustomFont returned by addFont');
  return requireInt32(code, 'font');
}

/**
 * A document being built. Call `dispose()` when done.
 *
 * A method that takes caller-made values reads `this.#h` last, in the native call itself, after every read of an
 * argument that could run caller code (an options getter, a forged object, a `Date` subclass), and passes native code
 * only values it has read once into locals. Caller code that disposes the document meanwhile then makes the call
 * throw instead of reaching native code with a freed handle. This assumes the engine's own built-ins
 * (`Number.isInteger`, `Function.prototype.call`, `Array.prototype.push`): code that replaces those already runs
 * with all the power of the process.
 */
export class PdfDocument {
  #handle;
  // The `CustomFont` of each code `addFont` returned, for `getPageBandStyle`.
  #fonts = new Map();

  constructor() {
    const handle = n.pdfgen_doc_new();
    if (handle === null) throw new PdfError(ERR_CORE, 'pdfgen_doc_new returned null');
    this.#handle = handle;
    docs.register(this, handle, this);
  }

  /** Version of the native library. */
  static get nativeVersion() {
    return n.pdfgen_version() ?? '';
  }

  get #h() {
    if (this.#handle === null) throw new Error('PdfDocument is disposed');
    return this.#handle;
  }

  /** Throws if the document is disposed: called first, so a disposed document is reported before a bad argument. */
  #open() {
    if (this.#handle === null) throw new Error('PdfDocument is disposed');
  }

  /**
   * Adds wrapped text. `font` is a `Font` value or a `CustomFont` returned by `addFont` on this same document;
   * a `CustomFont` from another document throws a TypeError, and a number that is not an int32 integer (1.5, NaN) a
   * RangeError before any native call.
   */
  addText(text, font = Font.Helvetica, size = 12) {
    this.#open();
    requireString(text, 'text');
    const code = requireFontCode(fontCode(font, this));
    check(n.pdfgen_doc_add_text(this.#h, text, code, size));
    return this;
  }

  /**
   * The width in points of `text` on one line in `font` at `size`: the sum of the advance widths of its characters
   * times `size / 1000`. The arguments, defaults and font rules are those of `addText`. There is no wrapping and no
   * kerning, and a newline is one more character (measure each line of a paragraph yourself). A built-in face is
   * measured as it is written, in WinAnsi: printable ASCII and U+00A0 to U+00FF are themselves, and every other
   * character (a control character, the euro sign, curly quotes, Cyrillic, CJK, an emoji) is drawn and measured as
   * `?`, once per character, not per UTF-16 unit. A `CustomFont` is measured by its glyph advances: a character with
   * no glyph counts as glyph 0, and none counts for less than 1/1000 em. The empty string is 0. The result is a
   * 32-bit float: `'Hello'` in Helvetica at 12 pt is 27.336 to within 0.001.
   *
   * A `text` that is not a string without NUL throws a `TypeError`, and a `font` that is not an int32 integer (or a
   * `CustomFont` of this document) a `TypeError` or `RangeError`, before any native call. An unknown font code, a
   * `size` that is not finite and above 0, or one so large that the width is not finite throws a `PdfError` with
   * code -3.
   * @param {string} text
   * @param {number | CustomFont} [font]
   * @param {number} [size]
   * @returns {number}
   */
  textWidth(text, font = Font.Helvetica, size = 12) {
    this.#open();
    requireString(text, 'text');
    const code = requireFontCode(fontCode(font, this));
    const out = [0];
    check(n.pdfgen_doc_text_width(this.#h, text, code, size, out));
    return out[0];
  }

  /**
   * The PostScript name of a font: `Helvetica`, `Helvetica-Bold`, `Courier` or `Courier-Bold` for a `Font` value, and
   * for a `CustomFont` of this document the name its file declares, cut to the characters `A-Za-z0-9_-` and 40 of them
   * (`Embedded` if none is left). A `CustomFont` of another document throws a `TypeError`, as for `addText`; a
   * `font` that is not an int32 integer throws a `TypeError` or `RangeError` before any native call, and an unknown
   * font code a `PdfError` with code -3.
   * @param {number | CustomFont} font
   * @returns {string}
   */
  fontName(font) {
    this.#open();
    const code = requireFontCode(fontCode(font, this));
    return readText((outData, outLen) => n.pdfgen_doc_font_name(this.#h, code, outData, outLen));
  }

  /**
   * Adds a TrueType font (a single font with glyf outlines; not CFF/OpenType, a collection or a variable font)
   * from `fontBytes` (copied) and returns a handle to pass to `addText`. The handle is valid for this document
   * only. Only the glyphs the document uses are embedded. There is no text shaping (no kerning, ligatures,
   * bidirectional text or complex scripts). The caller is responsible for the font's licence; a font whose
   * OS/2 fsType forbids embedding, subsetting or outlines is rejected with a `PdfError`.
   * @param {Uint8Array} fontBytes
   * @returns {CustomFont}
   */
  addFont(fontBytes) {
    if (!(fontBytes instanceof Uint8Array)) throw new TypeError('fontBytes must be a Buffer or Uint8Array');
    const out = [0];
    check(n.pdfgen_doc_add_font(this.#h, fontBytes, typedArrayLength.call(fontBytes), out));
    const font = new CustomFont(fontToken, this, out[0]);
    this.#fonts.set(out[0], font);
    return font;
  }

  /**
   * Gives a font from `addFont` a name that the CSS `font-family` of `addHtml` can use: 1 to 64 characters without
   * control characters, commas, quotes or backslashes. Names compare without regard to ASCII case or to runs of
   * white space; a regular and a bold face of one family are two names, `Name` and `Name Bold`. A bad name, a
   * name already taken, or more than 256 names throws a `PdfError` (code -3) and changes nothing. A `CustomFont`
   * from another document, or a value that is not one, throws a TypeError.
   * @param {string} name
   * @param {CustomFont} font
   */
  nameFont(name, font) {
    this.#open();
    requireString(name, 'name');
    const custom = customFontOf(font);
    if (custom === null) throw new TypeError('font must be a CustomFont returned by addFont');
    if (custom[0] !== this) throw new TypeError('font belongs to a different PdfDocument');
    check(n.pdfgen_doc_name_font(this.#h, name, custom[1]));
    return this;
  }

  /**
   * Sets a per-document limit; `limit` is a `Limit` value. Any value from the limit's floor up to its ceiling (the
   * default) is accepted. A `limit` that is not an int32 integer, or a `value` that is not a non-negative safe
   * integer, throws a `RangeError` before any native call. A value the library rejects (outside the limit's
   * range, a negative or unknown `limit` id, or already-added fonts that do not fit: more than `Limit.Fonts`,
   * a font file larger than `Limit.FontFileBytes`, or font files together above `Limit.ContentBytes`) throws a
   * `PdfError` with code -3 and keeps the old value. Call it before `addFont` and `addPng`: the font limits and
   * the content-bytes limit apply when a font is added, and the content-bytes limit when a PNG is added; pages,
   * columns and content bytes apply when the document is rendered, where exceeding one makes `render` fail with
   * a `PdfError` (code -4).
   * @param {number} limit
   * @param {number} value
   */
  setLimit(limit, value) {
    const h = this.#h;
    requireInt32(limit, 'limit');
    requireSize(value, 'value');
    check(n.pdfgen_doc_set_limit(h, limit, value));
    return this;
  }

  /**
   * The current value of a per-document limit; `limit` is a `Limit` value.
   * @param {number} limit
   * @returns {number}
   */
  getLimit(limit) {
    const h = this.#h;
    requireInt32(limit, 'limit');
    const out = [0];
    check(n.pdfgen_doc_get_limit(h, limit, out));
    return Number(out[0]);
  }

  /**
   * Sets one metadata field; `field` is a `MetadataField` value. `value` is a string; `null`, `undefined` or the
   * empty string clears the field. Text fields hold at most 64 KiB of UTF-8 and may not contain control
   * characters other than TAB, LF and CR. `Language` must be a BCP 47 tag of the form `en` or `en-GB`.
   * `Created` and `Modified` take ISO 8601 `YYYY-MM-DDTHH:MM:SS` followed by `Z` or `+HH:MM` / `-HH:MM`, with
   * no fractional seconds. `getMetadata` reads it back. Set metadata before `render`; nothing is written for a
   * document that sets none. A `field` that is not an int32 integer, or a `value` that is not a string, throws before
   * any native call. A rejected value (unknown field, bad characters, too long, bad language or date) throws a
   * `PdfError` with code -3 and keeps the old value.
   * @param {number} field
   * @param {string | null | undefined} value
   */
  setMetadata(field, value) {
    const h = this.#h;
    requireInt32(field, 'field');
    const text = value === null || value === undefined ? null : requireString(value, 'value');
    check(n.pdfgen_doc_set_metadata(h, field, text));
    return this;
  }

  /**
   * The value of one metadata field, or `null` if it is not set (never set, or cleared); `field` is a `MetadataField`
   * value. A text field comes back exactly as stored, UTF-8 round trip included (a character outside the Basic
   * Multilingual Plane, a newline). `Created` and `Modified` come back as ISO 8601 `YYYY-MM-DDTHH:MM:SS` followed by
   * `Z` or `+HH:MM` / `-HH:MM`, with the offset they were set with (`+00:00` comes back as `Z`); `getCreated` and
   * `getModified` give the same as a `Date`. A `field` that is not an int32 integer throws a `RangeError` before any
   * native call; an unknown field throws a `PdfError` with code -3.
   * @param {number} field
   * @returns {string | null}
   */
  getMetadata(field) {
    return this.#metadata(field);
  }

  #metadata(field) {
    this.#open();
    requireInt32(field, 'field');
    return readText((outData, outLen) => n.pdfgen_doc_get_metadata(this.#h, field, outData, outLen));
  }

  /**
   * Sets the PDF/A level `render` conforms to; `level` is a `PdfaLevel` value (`getPdfa` reads it back). A PDF/A file
   * has an XMP stream with the PDF/A identification (even with no metadata), no Info dictionary (the dates are in
   * the XMP), an sRGB output intent and the Print flag on link annotations, and it embeds every font. The four
   * built-in faces are not embedded, so every piece of text needs a `CustomFont` from `addFont`, and a table needs
   * `addTable(table, font)`. `render` throws a `PdfError` (code -4) whose message names the block (its zero-based
   * position among the blocks added, and its kind) or the band for text or a table in a built-in face, a header
   * or footer with text in a built-in face, an SVG with text, or a character the added font has no glyph for
   * (this includes the digits of `{page}`). Set the language with `setMetadata` too: PDF/A-4 recommends it. A
   * `level` that is not an int32 integer throws a `RangeError` before any native call; any value other than
   * `PdfaLevel.Off` or `PdfaLevel.A4` throws a `PdfError` with code -3 and keeps the old level.
   * @param {number} level
   */
  setPdfa(level) {
    const h = this.#h;
    requireInt32(level, 'level');
    check(n.pdfgen_doc_set_pdfa(h, level));
    return this;
  }

  /**
   * The PDF/A level set with `setPdfa`: a `PdfaLevel` value, `PdfaLevel.Off` for a new document.
   * @returns {number}
   */
  getPdfa() {
    const h = this.#h;
    const out = [0];
    check(n.pdfgen_doc_get_pdfa(h, out));
    return out[0];
  }

  /**
   * Sets the PDF/UA level `render` conforms to; `level` is a `PdfUaLevel` value (`getPdfUa` reads it back). PDF/UA-2
   * (ISO 14289-2) is a tagged file: a structure tree, marked content, the document title and language, and the
   * PDF/UA identification in the XMP. `render` throws a `PdfError` (code -4) whose message names the block (its
   * zero-based position among the blocks added, and its kind) or the band for text, a table or a header or footer
   * in a built-in face (add a font with `addFont`), a missing title or language (`setMetadata`), an image or SVG
   * with neither alternative text (`altLast`) nor `artifactLast`, a heading level that skips (the first heading is
   * 1), or a link on an image with no alternative text. `headingLast`, `altLast` and `artifactLast` are accepted
   * whether or not PDF/UA is on, and ignored when it is off. Combines with `setPdfa`. A `level` that is not an
   * int32 integer throws a `RangeError` before any native call; any value other than `PdfUaLevel.Off` or
   * `PdfUaLevel.Ua2` throws a `PdfError` with code -3 and keeps the old level.
   * @param {number} level
   */
  setPdfUa(level) {
    const h = this.#h;
    requireInt32(level, 'level');
    check(n.pdfgen_doc_set_pdfua(h, level));
    return this;
  }

  /**
   * The PDF/UA level set with `setPdfUa`: a `PdfUaLevel` value, `PdfUaLevel.Off` for a new document.
   * @returns {number}
   */
  getPdfUa() {
    const h = this.#h;
    const out = [0];
    check(n.pdfgen_doc_get_pdfua(h, out));
    return out[0];
  }

  /**
   * Encrypts the file `render` writes with AES-256 (ISO 32000-2 section 7.6, standard security handler revision 6).
   * The user password opens the file with the rights of `permissions` (a sum of `Permission` flags, default
   * `Permission.All`); the owner password opens it with every right. `null`, `undefined` and the empty string are the
   * same password: an empty user password lets anyone open the file (the restrictions still apply), and an empty owner
   * password means the same as the user password. A password is at most 127 bytes of UTF-8. Every `render` draws a new
   * key and new random values, so two renders of one document differ. A document that never calls this, or calls
   * `clearEncryption`, renders as before.
   *
   * `permissions` are a request that readers may ignore, not enforcement: a reader that opened the file with the user
   * password can drop them (qpdf decrypts such a file to a plain one), and some readers never honour them. The password
   * is the protection. `Permission.Accessibility` has no effect: PDF 2.0 deprecates that bit and requires writers to
   * set it, so text extraction for assistive technology is always allowed, and a `permissions` with and without it
   * gives the same file. The permissions are restricted when any of the other seven flags is missing.
   *
   * `render` throws a `PdfError` (code -4) for a PDF/A document, which forbids encryption. A PDF/UA document can be
   * encrypted.
   *
   * The password is used as the UTF-8 bytes of the string. SASLprep (RFC 4013), which ISO 32000-2 asks for, is not
   * implemented: no normalisation and no mapping, so a password that is not in NFC form, or that a reader maps
   * differently (a non-breaking space, say), will not open in a reader that does it. Use printable ASCII for a password
   * that must open everywhere.
   *
   * A password that is not a string (and not `null` or `undefined`), or one with a NUL or a lone surrogate, throws a
   * `TypeError`, and a `permissions` that is not an int32 integer throws a `RangeError`, both before any native call. A
   * password over 127 bytes, or a `permissions` outside 0 to 255, throws a `PdfError` with code -3. The library refuses
   * with a `PdfError` of code -4, whose message says why: both passwords empty; an empty user password with
   * unrestricted permissions (nothing would be protected); restricted permissions when the owner password is empty
   * or equal to the user password (whoever can open the file could lift the restrictions); and a password with a
   * control character (C0, DEL or C1). Whatever is refused, the document keeps its previous settings. An empty user
   * password with a different, non-empty owner password and restricted permissions is accepted: anyone can open the
   * file, and only the owner password lifts the restrictions.
   * @param {string | null | undefined} userPassword
   * @param {string | null | undefined} ownerPassword
   * @param {number} [permissions] a sum of `Permission` flags, default `Permission.All`
   */
  setEncryption(userPassword, ownerPassword, permissions = Permission.All) {
    const h = this.#h;
    const user = optionalPassword(userPassword, 'userPassword');
    const owner = optionalPassword(ownerPassword, 'ownerPassword');
    requireInt32(permissions, 'permissions');
    check(n.pdfgen_doc_set_encryption(h, ENCRYPT_AES256, user, owner, permissions));
    return this;
  }

  /** Switches encryption off again: `render` then writes a plain file, as for a document that never set it. */
  clearEncryption() {
    check(n.pdfgen_doc_set_encryption(this.#h, ENCRYPT_OFF, null, null, 0));
    return this;
  }

  /**
   * The encryption set with `setEncryption`: `enabled`, and `permissions`, the sum of `Permission` flags exactly as
   * passed (`Permission.Accessibility` is in it only if it was passed; it has no effect either way), or 0 when
   * encryption is off. A `setEncryption` that was refused leaves the previous values readable. The passwords are
   * secrets the library does not give back, so they are not part of the result.
   * @returns {{ enabled: boolean, permissions: number }}
   */
  getEncryption() {
    const h = this.#h;
    const level = [0];
    const permissions = [0];
    check(n.pdfgen_doc_get_encryption(h, level, permissions));
    return { enabled: level[0] === ENCRYPT_AES256, permissions: permissions[0] };
  }

  /**
   * Sets the creation date from a `Date`, written in UTC with a `Z` suffix. Milliseconds are truncated.
   * `null` or `undefined` clears it. An invalid `Date` or a non-`Date` throws before any native call; a year
   * outside 1 to 9999 is rejected by the library with a `PdfError` (code -3). `getCreated` reads it back.
   * @param {Date | null | undefined} date
   */
  setCreated(date) {
    return this.#setDate(MetadataField.Created, date);
  }

  /** Sets the modification date; same rules as `setCreated`. */
  setModified(date) {
    return this.#setDate(MetadataField.Modified, date);
  }

  /**
   * The creation date as a `Date`, or `null` if it is not set. A date set with an offset (`+08:00`) is read with it, so
   * the instant is the right one, but a `Date` is an instant and has no offset to keep: `getMetadata(MetadataField.Created)`
   * has the text with the offset it was set with. Milliseconds are 0.
   * @returns {Date | null}
   */
  getCreated() {
    return this.#getDate(MetadataField.Created);
  }

  /** The modification date; same rules as `getCreated`. */
  getModified() {
    return this.#getDate(MetadataField.Modified);
  }

  #getDate(field) {
    const text = this.#metadata(field);
    return text === null ? null : new Date(text);
  }

  #setDate(field, date) {
    this.#open();
    let text = null;
    if (date !== null && date !== undefined) {
      let ms;
      try {
        ms = dateTime.call(date);
      } catch {
        throw new TypeError('date must be a Date');
      }
      if (Number.isNaN(ms)) throw new RangeError('date is an invalid Date');
      const d = new Date(ms); // a plain Date: the methods below are the engine's, whatever `date` is
      const year = d.getUTCFullYear();
      const y = year < 0 ? `-${pad(-year, 4)}` : pad(year, 4);
      text =
        `${y}-${pad(d.getUTCMonth() + 1, 2)}-${pad(d.getUTCDate(), 2)}` +
        `T${pad(d.getUTCHours(), 2)}:${pad(d.getUTCMinutes(), 2)}:${pad(d.getUTCSeconds(), 2)}Z`;
    }
    check(n.pdfgen_doc_set_metadata(this.#h, field, text));
    return this;
  }

  /**
   * Sets or clears the text of one header or footer slot; `slot` is a `PageSlot` value. `text` is a string; `null`,
   * `undefined` or the empty string clears the slot. A text is at most 1024 bytes of UTF-8, may not contain control
   * characters other than TAB (drawn as a space), and may hold `{page}` (the page number), `{pages}` (the number
   * of the last page: first page number plus the page count minus 1), `{{` and `}}` (a literal `{` and `}`); any
   * other `{` or `}` is rejected. A document whose slots are all empty renders as before. `getPageText` reads it
   * back. A `slot` that is not an int32 integer, or a `text` that is not a string, throws before any native call. A
   * rejected slot or text throws a `PdfError` with code -3 and keeps the old text. `render` fails with a
   * `PdfError` (code -4) if the slots of a band overlap on some page or one is wider than the text width (495 pt by default).
   * @param {number} slot
   * @param {string | null | undefined} text
   */
  setPageText(slot, text) {
    const h = this.#h;
    requireInt32(slot, 'slot');
    const value = text === null || text === undefined ? null : requireString(text, 'text');
    check(n.pdfgen_doc_set_page_text(h, slot, value));
    return this;
  }

  /**
   * The text of one header or footer slot as set, or `null` if the slot has none; `slot` is a `PageSlot` value.
   * `{page}`, `{pages}`, `{{` and `}}` come back as written, not expanded. A `slot` that is not an int32 integer
   * throws a `RangeError` before any native call; an unknown slot throws a `PdfError` with code -3.
   * @param {number} slot
   * @returns {string | null}
   */
  getPageText(slot) {
    this.#open();
    requireInt32(slot, 'slot');
    return readText((outData, outLen) => n.pdfgen_doc_get_page_text(this.#h, slot, outData, outLen));
  }

  /**
   * Places a named anchor at the current position in the flow, a target for `linkLastToAnchor`. `name` must be a
   * string without NUL, else a TypeError is thrown before any native call. The name rules are checked by `render`,
   * which throws a `PdfError` (code -4) for an invalid or duplicate name or a link to an unknown anchor.
   * @param {string} name
   */
  addAnchor(name) {
    const h = this.#h;
    check(n.pdfgen_doc_add_anchor(h, requireString(name, 'name')));
    return this;
  }

  /**
   * Adds a bookmark (outline entry) for the current position. `level` is 1 to 8; a level outside that range throws
   * a `PdfError` with code -3, a `level` that is not an int32 integer a `RangeError`, and a `title` that is not a
   * string without NUL a TypeError, all before the document changes. `render` throws a `PdfError` (code -4) for an
   * invalid title or if the first bookmark is not level 1 or a level jumps by more than one.
   * @param {string} title
   * @param {number} level
   */
  addBookmark(title, level) {
    const h = this.#h;
    const t = requireString(title, 'title');
    requireInt32(level, 'level');
    check(n.pdfgen_doc_add_bookmark(h, t, level));
    return this;
  }

  /**
   * Makes the most recently added text, image or SVG block a link to the external `uri`. Throws a `PdfError` with code
   * -3 if there is no such block, it is already linked, or the URI is rejected (for example a `javascript:` URI).
   * @param {string} uri
   */
  linkLastToUri(uri) {
    const h = this.#h;
    check(n.pdfgen_doc_link_last(h, 0, requireString(uri, 'uri')));
    return this;
  }

  /**
   * Makes the most recently added text, image or SVG block a link to the anchor `name`, added with `addAnchor` before
   * or after it. Errors as for `linkLastToUri`; an unknown anchor is reported by `render` (`PdfError`, code -4).
   * @param {string} name
   */
  linkLastToAnchor(name) {
    const h = this.#h;
    check(n.pdfgen_doc_link_last(h, 1, requireString(name, 'name')));
    return this;
  }

  /**
   * Makes the most recently added text block a heading of `level` 1 to 6 (default: a paragraph). Throws a
   * `PdfError` with code -3 if the level is outside 1 to 6, there is no block, the last block is not text, or it
   * already has a role (`headingLast`, `altLast` or `artifactLast`). A `level` that is not an int32 integer throws a
   * `RangeError` before any native call. See `setPdfUa`.
   * @param {number} level
   */
  headingLast(level) {
    const h = this.#h;
    requireInt32(level, 'level');
    check(n.pdfgen_doc_heading_last(h, level));
    return this;
  }

  /**
   * Gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8 without control
   * characters other than TAB, LF and CR. A `text` that is not a string without NUL throws a `TypeError` before any
   * native call. Throws a `PdfError` with code -3 if the text is rejected, there is no block, the last block is not an
   * image or an SVG, or it already has a role. See `setPdfUa`.
   * @param {string} text
   */
  altLast(text) {
    const h = this.#h;
    check(n.pdfgen_doc_alt_last(h, requireString(text, 'text')));
    return this;
  }

  /**
   * Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by assistive
   * technology. Throws a `PdfError` with code -3 if there is no block, the last block is not an image, an SVG or
   * text, or it already has a role. See `setPdfUa`.
   */
  artifactLast() {
    check(n.pdfgen_doc_artifact_last(this.#h));
    return this;
  }

  /**
   * Annotates the most recently added block; `kind` is an `AnnotKind` value and `contents` the annotation's text,
   * 1 to 4096 bytes. `Highlight`, `Underline` and `StrikeOut` mark every line of a text block; `Note` goes on a text,
   * image or SVG block. A block carries at most one annotation of each kind and may also be a link. An unknown kind,
   * a rejected text, no block, a last block the kind does not apply to or a repeated kind throws a `PdfError` with
   * code -3 and the reason, and leaves the document unchanged. A `kind` that is not an int32 integer throws a
   * `RangeError`, and a `contents` that is not a string without NUL a `TypeError`, before any native call.
   * @param {number} kind
   * @param {string} contents
   */
  annotateLast(kind, contents) {
    const h = this.#h;
    requireInt32(kind, 'kind');
    check(n.pdfgen_doc_annotate_last(h, kind, requireString(contents, 'contents')));
    return this;
  }

  /**
   * Adds a text field as a block at the left margin. `options`: `value` (string, default empty), `width` (8 to 495
   * pt, default 200), `height` (8 to 700 pt, default 20), `required`, `readOnly`, `multiline` (booleans) and
   * `tooltip` (1 to 256 bytes). The field rules (the name: 1 to 128 printable ASCII bytes without `.`, unique in the
   * document; sizes; value; tooltip) are checked by `render`, which throws a `PdfError` (code -4) naming the block.
   * A size that is not finite and above 0 throws a `PdfError` with code -3 at once; a string that is not a string
   * without NUL, or a flag that is not a boolean, throws a `TypeError` before any native call. PDF/UA mode needs a
   * tooltip and refuses text fields; PDF/A mode refuses every field.
   * @param {string} name
   * @param {{value?: string, width?: number, height?: number, required?: boolean, readOnly?: boolean, multiline?: boolean, tooltip?: string}} [options]
   */
  addTextField(name, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const { flags, tooltip } = fieldOptions(options);
    const value = optionalString(options.value, 'value');
    const width = options.width ?? 200;
    const height = options.height ?? 20;
    check(n.pdfgen_doc_add_text_field(this.#h, nm, value, width, height, flags, tooltip));
    return this;
  }

  /**
   * Adds a check box as a block, a square of `options.size` points (8 to 100, default 14), ticked if `options.checked`.
   * Other options and errors as for `addTextField`; `multiline` throws a `PdfError` with code -3.
   * @param {string} name
   * @param {{checked?: boolean, size?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addCheckbox(name, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const { flags, tooltip } = fieldOptions(options);
    const checked = options.checked;
    if (checked !== undefined && typeof checked !== 'boolean') throw new TypeError('checked must be a boolean');
    const size = options.size ?? 14;
    check(n.pdfgen_doc_add_checkbox(this.#h, nm, checked ? 1 : 0, size, flags, tooltip));
    return this;
  }

  /**
   * Adds one radio button of the group `group` (the field's name) as a block, a square of `options.size` points (8 to
   * 100, default 14), on if `options.selected`. `exportValue` is the group's value when this button is on (1 to 64
   * printable ASCII bytes without `/`, unique in the group); add the buttons of a group one after the other, at most
   * one selected. Other options and errors as for `addTextField`; `multiline` throws a `PdfError` with code -3.
   * @param {string} group
   * @param {string} exportValue
   * @param {{selected?: boolean, size?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addRadio(group, exportValue, options = {}) {
    this.#open();
    const g = requireString(group, 'group');
    const ex = requireString(exportValue, 'exportValue');
    const { flags, tooltip } = fieldOptions(options);
    const selected = options.selected;
    if (selected !== undefined && typeof selected !== 'boolean') throw new TypeError('selected must be a boolean');
    const size = options.size ?? 14;
    check(n.pdfgen_doc_add_radio(this.#h, g, ex, selected ? 1 : 0, size, flags, tooltip));
    return this;
  }

  /**
   * Adds a drop-down of `choices` (an array of 1 to 256 strings of 1 to 256 bytes) as a block. `options.selected` is
   * the index of the chosen choice (default none). A negative index other than -1 throws a `PdfError` with code -3;
   * one past the choices is reported by `render` (code -4). `width` and `height` default to 200 and 20. Other
   * options and errors as for `addTextField`; `multiline` throws a `PdfError` with code -3.
   * @param {string} name
   * @param {string[]} choices
   * @param {{selected?: number, width?: number, height?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addDropdown(name, choices, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const opts = requireCells(choices);
    const { flags, tooltip } = fieldOptions(options);
    const picked = options.selected;
    const selected = picked === undefined || picked === null ? -1 : requireInt32(picked, 'selected');
    const width = options.width ?? 200;
    const height = options.height ?? 20;
    check(n.pdfgen_doc_add_dropdown(this.#h, nm, opts, opts.length, selected, width, height, flags, tooltip));
    return this;
  }

  /**
   * Adds a list box of `choices` (an array of 1 to 256 strings of 1 to 256 bytes) as a block. `options.selected` is
   * an array of the indexes of the chosen choices (default none); a negative index throws a `PdfError` with code -3,
   * one past the choices is reported by `render` (code -4). `options.multiSelect` allows more than one. `width` and
   * `height` default to 200 and 80. Other options and errors as for `addTextField`; `multiline` throws a `PdfError`
   * with code -3.
   * @param {string} name
   * @param {string[]} choices
   * @param {{selected?: number[], multiSelect?: boolean, width?: number, height?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addListBox(name, choices, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const opts = requireCells(choices);
    const { flags, tooltip } = fieldOptions(options);
    const picked = options.selected;
    const selected = [];
    if (picked !== undefined && picked !== null) {
      if (!Array.isArray(picked)) throw new TypeError('selected must be an array of integers');
      const length = picked.length; // one read of each element, as for `requireCells`
      for (let i = 0; i < length; i++) selected.push(requireInt32(picked[i], `selected[${i}]`));
    }
    const width = options.width ?? 200;
    const height = options.height ?? 80;
    check(n.pdfgen_doc_add_listbox(this.#h, nm, opts, opts.length, selected, selected.length, width, height, flags, tooltip));
    return this;
  }

  /**
   * Adds a push button labelled `caption` as a block. `action` is a `ButtonAction` value; `target` is the URL of
   * `Submit` or the URI of `Uri` (required), and must be `null` for `None` and `Reset`. A target on `None` or
   * `Reset` throws a `PdfError` with code -3; a missing one on `Submit` or `Uri` throws code -1, the C ABI's null
   * argument. `width` and `height` default to 120 and 24. Other options and errors as for
   * `addTextField`; `multiline` throws a `PdfError` with code -3.
   * @param {string} name
   * @param {string} caption
   * @param {number} action
   * @param {string | null} [target]
   * @param {{width?: number, height?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addPushButton(name, caption, action, target = null, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const cap = requireString(caption, 'caption');
    const act = requireInt32(action, 'action');
    const tgt = optionalString(target, 'target');
    const { flags, tooltip } = fieldOptions(options);
    const width = options.width ?? 120;
    const height = options.height ?? 24;
    check(n.pdfgen_doc_add_push_button(this.#h, nm, cap, act, tgt, width, height, flags, tooltip));
    return this;
  }

  /**
   * Adds an unsigned signature field as a block. `width` and `height` default to 200 and 50. Options and errors as
   * for `addTextField`; `multiline` throws a `PdfError` with code -3.
   * @param {string} name
   * @param {{width?: number, height?: number, required?: boolean, readOnly?: boolean, tooltip?: string}} [options]
   */
  addSignatureField(name, options = {}) {
    this.#open();
    const nm = requireString(name, 'name');
    const { flags, tooltip } = fieldOptions(options);
    const width = options.width ?? 200;
    const height = options.height ?? 50;
    check(n.pdfgen_doc_add_signature_field(this.#h, nm, width, height, flags, tooltip));
    return this;
  }

  /**
   * Sets the font and size of one band (default Helvetica, 9 pt); `band` is a `Band` value. `font` is a `Font`
   * value or a `CustomFont` returned by `addFont` on this same document, as for `addText`; a `CustomFont` from
   * another document throws a TypeError. `size` is 1 to 20 points. A `band` that is not an int32 integer throws a
   * `RangeError` before any native call. An unknown band or font code, or a size outside 1 to 20 (or NaN), throws
   * a `PdfError` with code -3 and keeps the old style.
   * @param {number} band
   * @param {number | CustomFont} font
   * @param {number} size
   */
  setPageBandStyle(band, font, size) {
    this.#open();
    requireInt32(band, 'band');
    const code = requireFontCode(fontCode(font, this));
    check(n.pdfgen_doc_set_page_band_style(this.#h, band, code, size));
    return this;
  }

  /**
   * The font and size of one band; `band` is a `Band` value. `font` is what `setPageBandStyle` takes: a `Font` value
   * for a built-in face, or the very `CustomFont` that `addFont` returned for an added one. `size` is in points (a
   * new document has Helvetica, 9) and is a 32-bit float, as the library keeps it. A `band` that is not an int32
   * integer throws a `RangeError` before any native call; an unknown band throws a `PdfError` with code -3.
   * @param {number} band
   * @returns {{ font: number | CustomFont, size: number }}
   */
  getPageBandStyle(band) {
    const h = this.#h;
    requireInt32(band, 'band');
    const font = [0];
    const size = [0];
    check(n.pdfgen_doc_get_page_band_style(h, band, font, size));
    const code = font[0];
    return { font: code < FIRST_CUSTOM_FONT ? code : this.#fonts.get(code), size: size[0] };
  }

  /**
   * Sets the number `{page}` shows on the first page (default 1, at most 1000000) and, if `skipFirstPage` is true,
   * leaves the first page without header and footer (its number still counts). A `firstPageNumber` that is not an
   * integer from 0 to 4294967295 throws a `RangeError`, and a `skipFirstPage` that is not a boolean throws a
   * `TypeError`, before any native call. A `firstPageNumber` above 1000000 throws a `PdfError` with code -3 and
   * keeps the old values.
   * @param {number} firstPageNumber
   * @param {boolean} skipFirstPage
   */
  setPageNumbering(firstPageNumber, skipFirstPage) {
    const h = this.#h;
    requireNonNegativeInt(firstPageNumber, 'firstPageNumber');
    if (typeof skipFirstPage !== 'boolean') throw new TypeError('skipFirstPage must be a boolean');
    check(n.pdfgen_doc_set_page_numbering(h, firstPageNumber, skipFirstPage ? 1 : 0));
    return this;
  }

  /**
   * The numbering set with `setPageNumbering`: `firstPageNumber`, the number `{page}` shows on the first page (1 for a
   * new document), and `skipFirstPage`, whether the first page has no header and footer (false for a new document).
   * @returns {{ firstPageNumber: number, skipFirstPage: boolean }}
   */
  getPageNumbering() {
    const h = this.#h;
    const first = [0];
    const skip = [0];
    check(n.pdfgen_doc_get_page_numbering(h, first, skip));
    return { firstPageNumber: first[0], skipFirstPage: skip[0] !== 0 };
  }

  /**
   * Sets the page size and margins, in points (1/72 in). The default is A4, 595 x 842, with 50 pt margins on all
   * sides. `width` and `height` are 72 to 14400; each margin is finite and at least 0; the text area (the page
   * less its margins) must stay at least 36 pt wide and 36 pt tall. All six arguments are required. Call it
   * before `addHtml`, which sizes tables to the text width when the HTML is added. `render` writes
   * `/MediaBox [0 0 width height]` in every page dictionary; a document that never calls this renders as before.
   * A value outside these ranges (or NaN) throws a `PdfError` with code -3 and keeps the old page.
   * @param {number} width
   * @param {number} height
   * @param {number} marginTop
   * @param {number} marginRight
   * @param {number} marginBottom
   * @param {number} marginLeft
   */
  setPage(width, height, marginTop, marginRight, marginBottom, marginLeft) {
    const h = this.#h;
    check(n.pdfgen_doc_set_page(h, width, height, marginTop, marginRight, marginBottom, marginLeft));
    return this;
  }

  /**
   * The page size and margins in points, as set by `setPage`: A4, 595 x 842 with 50 pt margins on every side for a new
   * document. The values are 32-bit floats, as the library keeps them: 612 and 36.5 come back as they are, 10.1 as
   * 10.100000381469727 (`Math.fround(10.1)`).
   * @returns {{ width: number, height: number, marginTop: number, marginRight: number, marginBottom: number, marginLeft: number }}
   */
  getPage() {
    const h = this.#h;
    const out = Array.from({ length: 6 }, () => [0]);
    check(n.pdfgen_doc_get_page(h, ...out));
    const [[width], [height], [marginTop], [marginRight], [marginBottom], [marginLeft]] = out;
    return { width, height, marginTop, marginRight, marginBottom, marginLeft };
  }

  addPageBreak() {
    check(n.pdfgen_doc_add_page_break(this.#h));
    return this;
  }

  /** Adds 8-bit RGB (`channels` = 3) or gray (1) pixels, drawn `widthPt` points wide. */
  addRawImage(width, height, channels, pixels, widthPt) {
    requireNonNegativeInt(width, 'width');
    requireNonNegativeInt(height, 'height');
    requireNonNegativeInt(channels, 'channels');
    if (!(pixels instanceof Uint8Array)) throw new TypeError('pixels must be a Buffer or Uint8Array');
    check(n.pdfgen_doc_add_image_raw(this.#h, width, height, channels, pixels, typedArrayLength.call(pixels), widthPt));
    return this;
  }

  addJpeg(jpeg, widthPt) {
    if (!(jpeg instanceof Uint8Array)) throw new TypeError('jpeg must be a Buffer or Uint8Array');
    check(n.pdfgen_doc_add_image_jpeg(this.#h, jpeg, typedArrayLength.call(jpeg), widthPt));
    return this;
  }

  /**
   * Adds a PNG, `widthPt` points wide; the height follows its aspect ratio. Any colour type and bit depth is
   * accepted. An alpha channel or a `tRNS` chunk becomes a soft mask. A file that is not a PNG the engine can read,
   * or that would decode to more than `Limit.ContentBytes` leaves after the image data the document already holds
   * (refused before it is inflated), throws a `PdfError` (code -4) and the document is unchanged; a `widthPt` that
   * is not finite and above 0 throws a `PdfError` with code -3.
   */
  addPng(png, widthPt) {
    if (!(png instanceof Uint8Array)) throw new TypeError('png must be a Buffer or Uint8Array');
    check(n.pdfgen_doc_add_image_png(this.#h, png, typedArrayLength.call(png), widthPt));
    return this;
  }

  /**
   * Adds an SVG as vector graphics, `widthPt` points wide; the height follows its aspect ratio. `svg` is UTF-8 SVG
   * text: a string (encoded here; one with a lone surrogate throws a `TypeError`), a `Buffer` or a `Uint8Array`.
   * The text is parsed now: a document outside the supported subset (see the README), malformed XML or one over
   * the limits throws a `PdfError` (code -4) whose message has the line and the feature, and the document is
   * unchanged. So does an SVG that would take all the SVGs of the document past a document-wide total (see the
   * README); its message names the total, not a line. A `widthPt` that is not finite and above 0 throws a
   * `PdfError` with code -3.
   * @param {string | Uint8Array} svg
   * @param {number} widthPt
   */
  addSvg(svg, widthPt) {
    let data = svg;
    if (typeof svg === 'string') {
      if (!svg.isWellFormed()) throw new TypeError('svg must not contain a lone surrogate');
      data = Buffer.from(svg, 'utf8');
    } else if (!(svg instanceof Uint8Array)) {
      throw new TypeError('svg must be a string, Buffer or Uint8Array');
    }
    check(n.pdfgen_doc_add_svg(this.#h, data, typedArrayLength.call(data), widthPt));
    return this;
  }

  /**
   * Parses a page or fragment of HTML and appends its blocks, in order: headings, paragraphs, lists, tables, links
   * and the rest of the documented subset of HTML and CSS (see the README). Anything outside the subset, and any
   * HTML over 16 MiB, throws a `PdfError` (code -4) whose message names it and its line, and the document is
   * unchanged. `options.bookmarks` (default `false`) also adds a bookmark for each heading `h1` to `h6`. The page
   * may name fonts added with `nameFont` in `font-family`. `html` is a string (one with a lone surrogate throws a
   * `TypeError`), a `Buffer` or a `Uint8Array` of UTF-8.
   * @param {string | Uint8Array} html
   * @param {{ bookmarks?: boolean }} [options]
   */
  addHtml(html, options = {}) {
    if (options === null || typeof options !== 'object') throw new TypeError('options must be an object');
    const { bookmarks = false } = options;
    if (typeof bookmarks !== 'boolean') throw new TypeError('options.bookmarks must be a boolean');
    let data = html;
    if (typeof html === 'string') {
      if (!html.isWellFormed()) throw new TypeError('html must not contain a lone surrogate');
      data = Buffer.from(html, 'utf8');
    } else if (!(html instanceof Uint8Array)) {
      throw new TypeError('html must be a string, Buffer or Uint8Array');
    }
    check(n.pdfgen_doc_add_html(this.#h, data, typedArrayLength.call(data), bookmarks ? 1 : 0));
    return this;
  }

  /**
   * Copies the table into the document; the caller still owns `table`. With a `CustomFont` from `addFont` on this
   * document, the header and the body are set in that font (widths come from its advances; an added font is one
   * face, so the header is not bold and its grey shading marks it). A `CustomFont` from another document throws a
   * TypeError. Without `font` the table is set in Helvetica; a built-in `Font` value is a `PdfError` (code -3).
   * @param {PdfTable} table
   * @param {CustomFont} [font]
   */
  addTable(table, font) {
    if (!isTable(table)) throw new TypeError('table must be a PdfTable');
    this.#open();
    if (font === undefined) {
      check(n.pdfgen_doc_add_table(this.#h, tableHandle(table)));
      return this;
    }
    const code = fontCode(font, this);
    requireInt32(code, 'font');
    check(n.pdfgen_doc_add_table_with_font(this.#h, tableHandle(table), code));
    return this;
  }

  /** Lays out the document and returns the PDF bytes as a Buffer. */
  render() {
    const outData = [null];
    const outLen = [0];
    check(n.pdfgen_doc_render(this.#h, outData, outLen));
    const [data] = outData;
    const [len] = outLen;
    try {
      return copyBytes(data, Number(len));
    } finally {
      n.pdfgen_buffer_free(data, len);
    }
  }

  /**
   * Renders the document (see `render`) and writes the PDF to `path`, a string or a `file:` URL, replacing a file that
   * is there. Returns nothing. The document is rendered in memory before the file is opened, so a render that fails
   * (a `PdfError`, code -4) creates no file and leaves an existing one as it was; a disposed document or a `path` that
   * is not a string without NUL or a URL throws before any render. A write that fails (a directory that does not
   * exist, no permission) throws the error of `node:fs`.
   * @param {string | URL} path
   */
  save(path) {
    this.#open();
    const target = path instanceof URL ? path : requireString(path, 'path');
    writeFileSync(target, this.render());
  }

  dispose() {
    const h = this.#handle;
    if (h === null) return;
    this.#handle = null;
    docs.unregister(this);
    n.pdfgen_doc_free(h);
  }

  [Symbol.dispose]() {
    this.dispose();
  }
}
