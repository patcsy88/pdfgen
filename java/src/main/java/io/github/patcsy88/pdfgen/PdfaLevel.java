package io.github.patcsy88.pdfgen;

/** The PDF/A levels of {@link PdfDocument#setPdfa(PdfaLevel)}. The ids match the C ABI {@code PDFGEN_PDFA_*} values. */
public enum PdfaLevel {
    /** An ordinary PDF 2.0 file (the default). */
    OFF(0),
    /** PDF/A-4 (ISO 19005-4), base level. */
    A4(4);

    final int id;

    PdfaLevel(int id) {
        this.id = id;
    }

    static PdfaLevel ofId(int id) {
        for (PdfaLevel level : values()) {
            if (level.id == id) {
                return level;
            }
        }
        throw new PdfException(Native.ERR_CORE, "unknown PDF/A level " + id);
    }
}
