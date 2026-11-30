package io.github.patcsy88.pdfgen;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import java.util.Locale;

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

    /**
     * Sets, or clears, one property of this document. There is no getter: keep the value if you need it again. Call it
     * before {@link #render()}; the properties are written when the document is rendered, and a document that sets
     * none renders as it always did.
     *
     * <p>A text field takes at most 64 KiB of UTF-8 and no control character other than TAB, LF and CR.
     * {@link MetadataField#LANGUAGE} takes a BCP 47 tag such as {@code en-GB}. {@link MetadataField#CREATED} and
     * {@link MetadataField#MODIFIED} take ISO 8601 as {@code YYYY-MM-DDTHH:MM:SS} followed by {@code Z} or
     * {@code +HH:MM} / {@code -HH:MM}, without fractional seconds; {@link #setCreated} and {@link #setModified} do the
     * formatting from an {@link OffsetDateTime}.
     *
     * <p>{@code null} or an empty string clears the field. Clearing every field leaves no metadata in the PDF.
     *
     * @throws NullPointerException if {@code field} is null
     * @throws IllegalArgumentException if {@code value} contains a NUL character
     * @throws PdfException with code -3 if the value is rejected (a control character, more than 64 KiB, a malformed
     *     language tag or date); the old value is kept
     */
    public PdfDocument setMetadata(MetadataField field, String value) {
        if (field == null) {
            throw new NullPointerException("field must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            // NULL clears, like "".
            MemorySegment c = value == null ? MemorySegment.NULL : utf8(arena, value, "value");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docSetMetadata(h.handle, field.id, c));
            }
        }
        return this;
    }

    /**
     * Sets the creation date (the PDF {@code /CreationDate} and {@code xmp:CreateDate}), or clears it with
     * {@code null}. Fractional seconds are truncated, not rounded, and an offset with a seconds part is cut toward
     * zero to whole minutes while keeping the same instant. A zero offset is written as {@code Z}. A year outside 1 to
     * 9999 is not special-cased: the native library rejects it. There is no getter; see
     * {@link #setMetadata(MetadataField, String)}.
     *
     * @throws PdfException with code -3 if the date is rejected; the old value is kept
     */
    public PdfDocument setCreated(OffsetDateTime created) {
        return setMetadata(MetadataField.CREATED, iso8601(created));
    }

    /**
     * Sets the modification date (the PDF {@code /ModDate}, {@code xmp:ModifyDate} and {@code xmp:MetadataDate}), or
     * clears it with {@code null}. Truncation, offsets and errors are those of {@link #setCreated}.
     *
     * @throws PdfException with code -3 if the date is rejected; the old value is kept
     */
    public PdfDocument setModified(OffsetDateTime modified) {
        return setMetadata(MetadataField.MODIFIED, iso8601(modified));
    }

    /**
     * Sets, or clears, the text of one header or footer slot. Call it before {@link #render()}; a document whose slots
     * are all empty renders without header and footer. {@code null} or an empty string clears the slot.
     *
     * <p>A text is at most 1024 bytes of UTF-8 and has no control character other than TAB (drawn as a space). It may
     * hold {@code {page}} (the page number), {@code {pages}} (the number of the last page: first page number plus the
     * page count minus 1), {@code {{} and {@code }}} (a literal brace); any other brace is rejected.
     * {@link #render()} throws {@link PdfException} with code -4 if the slots of a band overlap on some page or one is
     * wider than 495 pt.
     *
     * @throws NullPointerException if {@code slot} is null
     * @throws IllegalArgumentException if {@code text} contains a NUL character
     * @throws PdfException with code -3 if the text is rejected; the old text is kept
     */
    public PdfDocument setPageText(PageSlot slot, String text) {
        if (slot == null) {
            throw new NullPointerException("slot must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            // NULL clears, like "".
            MemorySegment c = text == null ? MemorySegment.NULL : utf8(arena, text, "text");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docSetPageText(h.handle, slot.id, c));
            }
        }
        return this;
    }

    /**
     * Sets the built-in font and size of the header or footer band (default Helvetica, 9 pt).
     *
     * @param size 1 to 20 points
     * @throws NullPointerException if {@code band} or {@code font} is null
     * @throws PdfException with code -3 if the size is outside 1 to 20 or NaN; the old style is kept
     */
    public PdfDocument setPageBandStyle(PageBand band, Font font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        return setPageBandStyle(band, font.code, size);
    }

    /**
     * Sets a font from {@link #addFont(byte[])} and a size for the header or footer band. The font must belong to this
     * document, otherwise {@link IllegalArgumentException} is thrown before anything is changed.
     *
     * @param size 1 to 20 points
     * @throws NullPointerException if {@code band} or {@code font} is null
     * @throws PdfException with code -3 if the size is outside 1 to 20 or NaN; the old style is kept
     */
    public PdfDocument setPageBandStyle(PageBand band, CustomFont font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        return setPageBandStyle(band, font.code(), size);
    }

    private PdfDocument setPageBandStyle(PageBand band, int fontCode, float size) {
        if (band == null) {
            throw new NullPointerException("band must not be null");
        }
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetPageBandStyle(h.handle, band.id, fontCode, size));
        }
        return this;
    }

    /**
     * Sets the number {@code {page}} shows on the first page (default 1) and whether the first page is left without
     * header and footer (its number still counts).
     *
     * @param firstPageNumber 0 to 1000000
     * @throws IllegalArgumentException if {@code firstPageNumber} is negative or does not fit in 32 bits
     * @throws PdfException with code -3 if {@code firstPageNumber} is above 1000000; the old values are kept
     */
    public PdfDocument setPageNumbering(long firstPageNumber, boolean skipFirstPage) {
        if (firstPageNumber < 0 || firstPageNumber > 0xFFFF_FFFFL) {
            throw new IllegalArgumentException("firstPageNumber must be between 0 and 4294967295");
        }
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetPageNumbering(h.handle, (int) firstPageNumber, skipFirstPage ? 1 : 0));
        }
        return this;
    }

    /**
     * Names the place of the next content as a target for {@link #linkLastToAnchor(String)}. The name rules are
     * checked when the document is rendered.
     *
     * @throws NullPointerException if {@code name} is null
     * @throws IllegalArgumentException if {@code name} contains a NUL character
     */
    public PdfDocument addAnchor(String name) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment c = utf8(arena, name, "name");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddAnchor(h.handle, c));
            }
        }
        return this;
    }

    /**
     * Adds a bookmark, an entry of the outline a viewer shows, for the place of the next content. The first bookmark
     * is level 1 and each next one is at most one level deeper than the one before; the title and this order are
     * checked when the document is rendered ({@link PdfException} with code -4).
     *
     * @param level 1 to 8
     * @throws NullPointerException if {@code title} is null
     * @throws IllegalArgumentException if {@code title} contains a NUL character
     * @throws PdfException with code -3 if {@code level} is outside 1 to 8
     */
    public PdfDocument addBookmark(String title, int level) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment c = utf8(arena, title, "title");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddBookmark(h.handle, c, level));
            }
        }
        return this;
    }

    /**
     * Makes the most recently added text or image block a link to an external URI. A block takes one link.
     *
     * @throws NullPointerException if {@code uri} is null
     * @throws IllegalArgumentException if {@code uri} contains a NUL character
     * @throws PdfException with code -3 if there is no block, the block is already linked or the URI is rejected
     *     (for example a {@code javascript:} URI)
     */
    public PdfDocument linkLastToUri(String uri) {
        return linkLast(Native.LINK_URI, uri, "uri");
    }

    /**
     * Makes the most recently added text or image block a link to an anchor added with {@link #addAnchor(String)},
     * before or after the block. {@link #render()} throws {@link PdfException} with code -4 if there is no such
     * anchor.
     *
     * @throws NullPointerException if {@code name} is null
     * @throws IllegalArgumentException if {@code name} contains a NUL character
     * @throws PdfException with code -3 if there is no block or the block is already linked
     */
    public PdfDocument linkLastToAnchor(String name) {
        return linkLast(Native.LINK_ANCHOR, name, "name");
    }

    private PdfDocument linkLast(int kind, String target, String what) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment c = utf8(arena, target, what);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docLinkLast(h.handle, kind, c));
            }
        }
        return this;
    }

    /** {@code YYYY-MM-DDTHH:MM:SS} plus {@code Z} or {@code +HH:MM}, truncated to the second; null stays null. */
    private static String iso8601(OffsetDateTime t) {
        if (t == null) {
            return null;
        }
        int offset = t.getOffset().getTotalSeconds();
        if (offset % 60 != 0) {
            t = t.withOffsetSameInstant(ZoneOffset.ofTotalSeconds(offset / 60 * 60));
            offset = t.getOffset().getTotalSeconds();
        }
        StringBuilder s = new StringBuilder(25);
        s.append(String.format(Locale.ROOT, "%04d-%02d-%02dT%02d:%02d:%02d", t.getYear(), t.getMonthValue(),
                t.getDayOfMonth(), t.getHour(), t.getMinute(), t.getSecond()));
        if (offset == 0) {
            s.append('Z');
        } else {
            int minutes = Math.abs(offset) / 60;
            s.append(offset < 0 ? '-' : '+').append(String.format(Locale.ROOT, "%02d:%02d", minutes / 60, minutes % 60));
        }
        return s.toString();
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
