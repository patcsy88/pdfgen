package io.github.patcsy88.pdfgen;

/**
 * The font and the size of the header or footer band, as {@link PdfDocument#getPageBandStyle(PageBand)} reads them.
 * A new document has Helvetica at 9 points in both bands.
 *
 * @param font the type {@link PdfDocument#setPageBandStyle(PageBand, Font, float)} or
 *     {@link PdfDocument#setPageBandStyle(PageBand, CustomFont, float)} took: a {@link Font} for a built-in face, or
 *     the very {@link CustomFont} that {@link PdfDocument#addFont(byte[])} returned. Never null.
 * @param size the size in points, 1 to 20
 */
public record BandStyle(Object font, float size) {
}
