package io.github.patcsy88.pdfgen;

/**
 * A header or footer slot for {@link PdfDocument#setPageText(PageSlot, String)}. Header texts sit on a baseline 30 pt
 * from the top edge, footer texts 30 pt from the bottom edge. Left text starts at x = 50, right text ends at x = 545
 * and centre text is centred on the page. Nothing is set by default.
 */
public enum PageSlot {
    HEADER_LEFT(0),
    HEADER_CENTER(1),
    HEADER_RIGHT(2),
    FOOTER_LEFT(3),
    FOOTER_CENTER(4),
    FOOTER_RIGHT(5);

    final int id;

    PageSlot(int id) {
        this.id = id;
    }
}
