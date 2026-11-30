// Node.js wrapper over the pdfgen C ABI, mirroring the .NET wrapper (dotnet/PdfGen).
import { OK, copyBytes, n } from './native.js';

/** The four built-in faces. Values match the C ABI font codes. */
export const Font = Object.freeze({
  Helvetica: 0,
  HelveticaBold: 1,
  Courier: 2,
  CourierBold: 3,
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

function requireString(value, name) {
  if (typeof value !== 'string') throw new TypeError(`${name} must be a string`);
  if (value.includes('\0')) throw new TypeError(`${name} must not contain a NUL character`);
  return value;
}

function requireCells(cells) {
  if (!Array.isArray(cells)) throw new TypeError('cells must be an array of strings');
  cells.forEach((c, i) => requireString(c, `cells[${i}]`));
  return cells;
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

// Frees native objects that were never disposed explicitly.
const docs = new FinalizationRegistry((h) => n.pdfgen_doc_free(h));
const tables = new FinalizationRegistry((h) => n.pdfgen_table_free(h));

/** A table under construction. Call `dispose()` after adding it to a document. */
export class PdfTable {
  #handle;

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
    check(n.pdfgen_table_set_header(this.handle, requireCells(cells), cells.length));
    return this;
  }

  addRow(...cells) {
    check(n.pdfgen_table_add_row(this.handle, requireCells(cells), cells.length));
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

  constructor(token, document, code) {
    if (token !== fontToken) throw new TypeError('CustomFont is created by PdfDocument.addFont');
    this.#document = document;
    this.#code = code;
  }

  /** The document that owns this font. */
  get document() {
    return this.#document;
  }

  /** The font code of the C ABI (4 or more). */
  get code() {
    return this.#code;
  }
}

/** A document being built. Call `dispose()` when done. */
export class PdfDocument {
  #handle;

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

  /**
   * Adds wrapped text. `font` is a `Font` value or a `CustomFont` returned by `addFont` on this same document;
   * a `CustomFont` from another document throws a TypeError.
   */
  addText(text, font = Font.Helvetica, size = 12) {
    const h = this.#h;
    requireString(text, 'text');
    if (font instanceof CustomFont) {
      if (font.document !== this) throw new TypeError('font belongs to a different PdfDocument');
      font = font.code;
    }
    check(n.pdfgen_doc_add_text(h, text, font, size));
    return this;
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
    return new CustomFont(fontToken, this, out[0]);
  }

  /**
   * Sets a per-document limit; `limit` is a `Limit` value. Any value from the limit's floor up to its ceiling (the
   * default) is accepted. A `limit` that is not an int32 integer, or a `value` that is not a non-negative safe
   * integer, throws a `RangeError` before any native call. A value the library rejects (outside the limit's
   * range, a negative or unknown `limit` id, or already-added fonts that do not fit: more than `Limit.Fonts`,
   * a font file larger than `Limit.FontFileBytes`, or font files together above `Limit.ContentBytes`) throws a
   * `PdfError` with code -3 and keeps the old value. Call it before `addFont`: the font limits and the
   * content-bytes limit apply when a font is added; pages, columns and content bytes apply when the document is
   * rendered, where exceeding one makes `render` fail with a `PdfError` (code -4).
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
   * no fractional seconds. There is no getter. Set metadata before `render`; nothing is written for a document
   * that sets none. A `field` that is not an int32 integer, or a `value` that is not a string, throws before any
   * native call. A rejected value (unknown field, bad characters, too long, bad language or date) throws a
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
   * Sets the creation date from a `Date`, written in UTC with a `Z` suffix. Milliseconds are truncated.
   * `null` or `undefined` clears it. An invalid `Date` or a non-`Date` throws before any native call; a year
   * outside 1 to 9999 is rejected by the library with a `PdfError` (code -3). There is no getter; see `setMetadata`.
   * @param {Date | null | undefined} date
   */
  setCreated(date) {
    return this.#setDate(MetadataField.Created, date);
  }

  /** Sets the modification date; same rules as `setCreated`. */
  setModified(date) {
    return this.#setDate(MetadataField.Modified, date);
  }

  #setDate(field, date) {
    const h = this.#h;
    let text = null;
    if (date !== null && date !== undefined) {
      if (!(date instanceof Date)) throw new TypeError('date must be a Date');
      const ms = date.getTime();
      if (Number.isNaN(ms)) throw new RangeError('date is an invalid Date');
      const year = date.getUTCFullYear();
      const y = year < 0 ? `-${pad(-year, 4)}` : pad(year, 4);
      text =
        `${y}-${pad(date.getUTCMonth() + 1, 2)}-${pad(date.getUTCDate(), 2)}` +
        `T${pad(date.getUTCHours(), 2)}:${pad(date.getUTCMinutes(), 2)}:${pad(date.getUTCSeconds(), 2)}Z`;
    }
    check(n.pdfgen_doc_set_metadata(h, field, text));
    return this;
  }

  /**
   * Sets or clears the text of one header or footer slot; `slot` is a `PageSlot` value. `text` is a string; `null`,
   * `undefined` or the empty string clears the slot. A text is at most 1024 bytes of UTF-8, may not contain control
   * characters other than TAB (drawn as a space), and may hold `{page}` (the page number), `{pages}` (the number
   * of the last page: first page number plus the page count minus 1), `{{` and `}}` (a literal `{` and `}`); any
   * other `{` or `}` is rejected. A document whose slots are all empty renders as before. There is no getter.
   * A `slot` that is not an int32 integer, or a `text` that is not a string, throws before any native call. A
   * rejected slot or text throws a `PdfError` with code -3 and keeps the old text. `render` fails with a
   * `PdfError` (code -4) if the slots of a band overlap on some page or one is wider than 495 pt.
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
   * Makes the most recently added text or image block a link to the external `uri`. Throws a `PdfError` with code
   * -3 if there is no such block, it is already linked, or the URI is rejected (for example a `javascript:` URI).
   * @param {string} uri
   */
  linkLastToUri(uri) {
    const h = this.#h;
    check(n.pdfgen_doc_link_last(h, 0, requireString(uri, 'uri')));
    return this;
  }

  /**
   * Makes the most recently added text or image block a link to the anchor `name`, added with `addAnchor` before
   * or after it. Errors as for `linkLastToUri`; an unknown anchor is reported by `render` (`PdfError`, code -4).
   * @param {string} name
   */
  linkLastToAnchor(name) {
    const h = this.#h;
    check(n.pdfgen_doc_link_last(h, 1, requireString(name, 'name')));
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
    const h = this.#h;
    requireInt32(band, 'band');
    if (font instanceof CustomFont) {
      if (font.document !== this) throw new TypeError('font belongs to a different PdfDocument');
      font = font.code;
    }
    check(n.pdfgen_doc_set_page_band_style(h, band, font, size));
    return this;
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

  /** Copies the table into the document; the caller still owns `table`. */
  addTable(table) {
    if (!(table instanceof PdfTable)) throw new TypeError('table must be a PdfTable');
    check(n.pdfgen_doc_add_table(this.#h, table.handle));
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
