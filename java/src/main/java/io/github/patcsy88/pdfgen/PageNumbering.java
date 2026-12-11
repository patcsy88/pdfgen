package io.github.patcsy88.pdfgen;

/**
 * The page numbering of a document, as {@link PdfDocument#getPageNumbering()} reads it and
 * {@link PdfDocument#setPageNumbering(long, boolean)} sets it.
 *
 * @param firstPageNumber the number {@code {page}} shows on the first page (1 for a new document), 0 to 1000000
 * @param skipFirstPage whether the first page has no header and footer (its number still counts)
 */
public record PageNumbering(long firstPageNumber, boolean skipFirstPage) {
}
