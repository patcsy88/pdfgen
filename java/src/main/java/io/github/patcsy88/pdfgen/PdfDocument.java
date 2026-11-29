package io.github.patcsy88.pdfgen;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Files;
import java.nio.file.Path;

/** A document being built. Close it when done. Not thread-safe: use one instance per thread. */
public final class PdfDocument extends NativeHandle {
    public PdfDocument() {
        super("PdfDocument", create(), false);
    }

    private static MemorySegment create() {
        MemorySegment handle = Native.get().docNew();
        if (handle.equals(MemorySegment.NULL)) {
            throw new PdfException(Native.ERR_CORE, "pdfgen_doc_new returned null");
        }
        return handle;
    }

    /**
     * Sets a limit of this document to any value from its floor up to its ceiling; the accepted range of each is
     * listed on {@link Limit}. Call it before {@link #addFont(byte[])}: the font limits and the content-bytes limit
     * apply when a font is added; pages, columns and content bytes apply when the document is rendered, where
     * exceeding one makes {@link #render()} throw {@link PdfException}.
     * {@link Limit#CONTENT_BYTES} is a document-wide total of page content, image data and font files used.
     *
     * @throws IllegalArgumentException if {@code value} is negative
     * @throws PdfException with code -3 if {@code value} is outside the range of {@code limit}, or the fonts already
     *     added do not fit: more fonts than {@link Limit#FONTS}, a font file larger than {@link Limit#FONT_FILE_BYTES},
     *     or font files together above {@link Limit#CONTENT_BYTES}; the old limit is kept
     */
    public PdfDocument setLimit(Limit limit, long value) {
        if (limit == null) {
            throw new NullPointerException("limit must not be null");
        }
        if (value < 0) {
            throw new IllegalArgumentException("value must not be negative");
        }
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetLimit(h.handle, limit.id, value));
        }
        return this;
    }

    /** The current value of a limit of this document; its ceiling until lowered with {@link #setLimit}. */
    public long getLimit(Limit limit) {
        if (limit == null) {
            throw new NullPointerException("limit must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = arena.allocate(ValueLayout.JAVA_LONG);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docGetLimit(h.handle, limit.id, out));
            }
            return out.get(ValueLayout.JAVA_LONG, 0);
        }
    }

    /** Version of the native library. */
    public static String nativeVersion() {
        return Native.get().versionString();
    }

    public PdfDocument addText(String text, Font font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        return addText(text, font.code, size);
    }

    /**
     * Adds text in a font from {@link #addFont(byte[])}. The font must belong to this document, otherwise
     * {@link IllegalArgumentException} is thrown before anything is added. A character the font has no glyph for is
     * drawn as the font's glyph 0; there is no text shaping (no kerning, ligatures, bidirectional text or complex
     * scripts).
     */
    public PdfDocument addText(String text, CustomFont font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        return addText(text, font.code(), size);
    }

    private PdfDocument addText(String text, int fontCode, float size) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment utf8 = utf8(arena, text, "text");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddText(h.handle, utf8, fontCode, size));
            }
        }
        return this;
    }

    /**
     * Adds a TrueType font (a single font with glyf outlines; not CFF/OpenType, a collection or a variable font) and
     * returns a handle for {@link #addText(String, CustomFont, float)}. The handle is valid for this document only.
     * The bytes are copied. Only the glyphs the document uses are embedded; a font no text uses is not written.
     * There is no text shaping. At most 16 MiB per font file and 64 fonts per document. The caller is responsible for
     * the font's licence; a font whose OS/2 fsType forbids embedding, subsetting or outlines is rejected.
     *
     * @throws PdfException if the bytes are not a usable font or a limit is passed
     */
    public CustomFont addFont(byte[] ttf) {
        if (ttf == null) {
            throw new NullPointerException("ttf must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, ttf);
            MemorySegment out = arena.allocate(ValueLayout.JAVA_INT);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddFont(h.handle, data, ttf.length, out));
            }
            return new CustomFont(this, out.get(ValueLayout.JAVA_INT, 0));
        }
    }

    /** Adds 12 pt Helvetica text. */
    public PdfDocument addText(String text) {
        return addText(text, Font.HELVETICA, 12f);
    }

    public PdfDocument addPageBreak() {
        try (Hold h = hold()) {
            PdfException.check(Native.get().docAddPageBreak(h.handle));
        }
        return this;
    }

    /** Adds 8-bit RGB ({@code channels} = 3) or gray (1) pixels, drawn {@code widthPt} points wide. */
    public PdfDocument addRawImage(int width, int height, int channels, byte[] pixels, float widthPt) {
        unsigned(width, "width");
        unsigned(height, "height");
        unsigned(channels, "channels");
        if (pixels == null) {
            throw new NullPointerException("pixels must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, pixels);
            try (Hold h = hold()) {
                PdfException.check(
                        Native.get().docAddImageRaw(h.handle, width, height, channels, data, pixels.length, widthPt));
            }
        }
        return this;
    }

    public PdfDocument addJpeg(byte[] jpeg, float widthPt) {
        if (jpeg == null) {
            throw new NullPointerException("jpeg must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, jpeg);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddImageJpeg(h.handle, data, jpeg.length, widthPt));
            }
        }
        return this;
    }

    /** Copies the table into the document; the caller still owns {@code table}. */
    public PdfDocument addTable(PdfTable table) {
        if (table == null) {
            throw new NullPointerException("table must not be null");
        }
        try (Hold d = hold(); Hold t = table.hold()) {
            PdfException.check(Native.get().docAddTable(d.handle, t.handle));
        }
        return this;
    }

    /** Lays out the document and returns the PDF bytes. */
    public byte[] render() {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment outData = arena.allocate(ValueLayout.ADDRESS);
            MemorySegment outLen = arena.allocate(ValueLayout.JAVA_LONG);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docRender(h.handle, outData, outLen));
            }
            long len = outLen.get(ValueLayout.JAVA_LONG, 0);
            MemorySegment data = outData.get(ValueLayout.ADDRESS, 0);
            try {
                return data.reinterpret(len).toArray(ValueLayout.JAVA_BYTE);
            } finally {
                Native.get().bufferFree(data, len);
            }
        }
    }

    /** Renders the document and writes it to {@code path}. */
    public void save(Path path) throws IOException {
        Files.write(path, render());
    }
}
