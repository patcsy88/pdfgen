package io.github.patcsy88.pdfgen;

/** The header or footer band, for {@link PdfDocument#setPageBandStyle(PageBand, Font, float)}. */
public enum PageBand {
    HEADER(0),
    FOOTER(1);

    final int id;

    PageBand(int id) {
        this.id = id;
    }
}
