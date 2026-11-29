package io.github.patcsy88.pdfgen;

/**
 * A per-document limit for {@link PdfDocument#setLimit(Limit, long)} and {@link PdfDocument#getLimit(Limit)}. Each
 * limit starts at its ceiling, which is also the highest value it accepts; any value from its floor up to the ceiling may be set.
 */
public enum Limit {
    /** Pages rendered: 1 to 10000, default 10000. */
    PAGES(0),
    /**
     * Document-wide total of uncompressed page content, image data and font files used: 1 to 268435456 (256 MiB),
     * default 268435456. Setting it below the font files already added fails with code -3.
     */
    CONTENT_BYTES(1),
    /** Columns of a table: 1 to 256, default 256. */
    COLUMNS(2),
    /** Fonts added with {@link PdfDocument#addFont(byte[])}: 0 to 64, default 64. */
    FONTS(3),
    /** Size of one font file in bytes: 1 to 16777216 (16 MiB), default 16777216. */
    FONT_FILE_BYTES(4);

    final int id;

    Limit(int id) {
        this.id = id;
    }
}
