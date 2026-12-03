package io.github.patcsy88.pdfgen;

/** The annotation kinds of {@link PdfDocument#annotateLast(PdfAnnotKind, String)}. The ids match the C ABI {@code PDFGEN_ANNOT_*} values. */
public enum PdfAnnotKind {
    /** A yellow highlight over each line of a text block. */
    HIGHLIGHT(0),
    /** A red line under each line of a text block. */
    UNDERLINE(1),
    /** A red line through each line of a text block. */
    STRIKEOUT(2),
    /** A sticky note in the left margin, on a text, image or SVG block. */
    NOTE(3);

    final int id;

    PdfAnnotKind(int id) {
        this.id = id;
    }
}
