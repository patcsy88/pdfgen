package io.github.patcsy88.pdfgen;

/**
 * A document property for {@link PdfDocument#setMetadata(MetadataField, String)}. The text fields take any text of at
 * most 64 KiB of UTF-8 without control characters other than TAB, LF and CR; {@link #LANGUAGE} and the two dates have
 * their own format, given on each constant.
 */
public enum MetadataField {
    /** The document title. */
    TITLE(0),
    /** The author. */
    AUTHOR(1),
    /** The subject (a short description of the document). */
    SUBJECT(2),
    /** The keywords, as one string. */
    KEYWORDS(3),
    /** The tool that made the source of the document. */
    CREATOR(4),
    /** The library that wrote the PDF. Never filled in by default; {@link PdfDocument#nativeVersion()} may be used. */
    PRODUCER(5),
    /** A BCP 47 language tag such as {@code en-GB}: 2 to 8 letters, then groups of 1 to 8 letters or digits after hyphens. */
    LANGUAGE(6),
    /** The creation date as ISO 8601, {@code 2026-11-29T14:45:26+08:00} or {@code ...Z}; see {@link PdfDocument#setCreated}. */
    CREATED(7),
    /** The modification date, in the format of {@link #CREATED}; see {@link PdfDocument#setModified}. */
    MODIFIED(8);

    final int id;

    MetadataField(int id) {
        this.id = id;
    }
}
