package io.github.patcsy88.pdfgen;

/**
 * A TrueType font added with {@link PdfDocument#addFont(byte[])}. The handle is valid for that document only: using
 * it with another document is rejected, and it stops working when its document is closed.
 */
public final class CustomFont {
    private final PdfDocument owner;
    private final int code;

    CustomFont(PdfDocument owner, int code) {
        this.owner = owner;
        this.code = code;
    }

    PdfDocument owner() {
        return owner;
    }

    int code() {
        return code;
    }
}
