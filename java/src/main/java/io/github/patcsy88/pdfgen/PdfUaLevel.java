package io.github.patcsy88.pdfgen;

/** The PDF/UA levels of {@link PdfDocument#setPdfUa(PdfUaLevel)}. The ids match the C ABI {@code PDFGEN_PDFUA_*} values. */
public enum PdfUaLevel {
    /** An ordinary, untagged PDF 2.0 file (the default). */
    OFF(0),
    /** PDF/UA-2 (ISO 14289-2): a tagged file. */
    UA2(2);

    final int id;

    PdfUaLevel(int id) {
        this.id = id;
    }

    static PdfUaLevel ofId(int id) {
        for (PdfUaLevel level : values()) {
            if (level.id == id) {
                return level;
            }
        }
        throw new PdfException(Native.ERR_CORE, "unknown PDF/UA level " + id);
    }
}
