package io.github.patcsy88.pdfgen;

/**
 * The page size and the margins of a document, all in points (1/72 inch), as {@link PdfDocument#getPage()} reads them
 * and {@link PdfDocument#setPage(float, float, float, float, float, float)} sets them. A new document is A4, 595 x 842,
 * with 50 points of margin on every side.
 */
public record PageSetup(float width, float height, float marginTop, float marginRight, float marginBottom,
        float marginLeft) {
}
