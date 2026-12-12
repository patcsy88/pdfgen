package io.github.patcsy88.pdfgen;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.OptionalInt;
import java.util.Set;

/** A document being built. Close it when done. Not thread-safe: use one instance per thread. */
public final class PdfDocument extends NativeHandle {
    /** The fonts {@link #addFont(byte[])} handed out, by code. Guarded by the handle lock, like every native call. */
    private final Map<Integer, CustomFont> fonts = new HashMap<>();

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
     * listed on {@link Limit}. Call it before {@link #addFont(byte[])} and {@link #addPng(byte[], float)}: the font
     * limits and the content-bytes limit apply when a font is added, and the content-bytes limit when a PNG is
     * added; pages, columns and content bytes apply when the document is rendered, where exceeding one makes
     * {@link #render()} throw {@link PdfException}.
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
     * Sets, or clears, one property of this document; {@link #getMetadata(MetadataField)} reads it back. Call it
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
     * Reads one property of this document as {@link #setMetadata(MetadataField, String)} stored it: a text field
     * exactly as set (UTF-8, so a character outside the Basic Multilingual Plane survives), a date as ISO 8601
     * ({@code 2026-11-29T14:45:26+08:00}, with {@code Z} for a zero offset, which is also how a date set as
     * {@code +00:00} reads). {@link #getCreated()} and {@link #getModified()} return the dates as
     * {@link OffsetDateTime}.
     *
     * @return the value, or {@code null} if the field was never set or has been cleared
     * @throws NullPointerException if {@code field} is null
     */
    public String getMetadata(MetadataField field) {
        if (field == null) {
            throw new NullPointerException("field must not be null");
        }
        return readText((doc, data, len) -> Native.get().docGetMetadata(doc, field.id, data, len));
    }

    /**
     * Sets the PDF/A level {@link #render()} conforms to: {@link PdfaLevel#OFF} (the default, an ordinary PDF 2.0 file)
     * or {@link PdfaLevel#A4}. A PDF/A file has an XMP stream with the PDF/A identification (even with no metadata),
     * no Info dictionary (the dates are in the XMP), an sRGB output intent and the Print flag on link annotations, and
     * it embeds every font. The built-in faces are not embedded, so every piece of text needs a font from
     * {@link #addFont(byte[])} and a table needs {@link #addTable(PdfTable, CustomFont)}.
     *
     * <p>{@link #render()} throws {@link PdfException} with code -4, and a message that names the block (its zero-based
     * position among the blocks added, and its kind) or the band, for text or a table in a built-in face, a header or
     * footer with text in a built-in face, an SVG with text, or a character the added font has no glyph for (this
     * includes the digits of {@code {page}}). Set the language with {@link MetadataField#LANGUAGE} too: PDF/A-4
     * recommends it.
     *
     * @throws NullPointerException if {@code level} is null
     */
    public PdfDocument setPdfa(PdfaLevel level) {
        if (level == null) {
            throw new NullPointerException("level must not be null");
        }
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetPdfa(h.handle, level.id));
        }
        return this;
    }

    /** The PDF/A level {@link #render()} conforms to; {@link PdfaLevel#OFF} until {@link #setPdfa(PdfaLevel)}. */
    public PdfaLevel getPdfa() {
        return PdfaLevel.ofId(readInt((doc, out) -> Native.get().docGetPdfa(doc, out)));
    }

    /**
     * Sets the PDF/UA level {@link #render()} conforms to: {@link PdfUaLevel#OFF} (the default, an ordinary PDF 2.0
     * file) or {@link PdfUaLevel#UA2} (PDF/UA-2, ISO 14289-2: a tagged file with a structure tree, marked content,
     * the document title and language, and the PDF/UA identification in the XMP). It combines with
     * {@link #setPdfa(PdfaLevel)}.
     *
     * <p>{@link #render()} throws {@link PdfException} with code -4, and a message that names the block (its zero-based
     * position among the blocks added, and its kind) or the band, for text, a table or a header or footer in a
     * built-in face (add a font with {@link #addFont(byte[])}), a missing title or language
     * ({@link #setMetadata(MetadataField, String)}), an image or SVG with neither alternative text
     * ({@link #altLast(String)}) nor {@link #artifactLast()}, a heading level that skips (the first heading is 1), or
     * a link on an image with no alternative text. {@link #headingLast(int)}, {@link #altLast(String)} and
     * {@link #artifactLast()} are accepted whether or not PDF/UA is on, and ignored when it is off.
     *
     * @throws NullPointerException if {@code level} is null
     */
    public PdfDocument setPdfUa(PdfUaLevel level) {
        if (level == null) {
            throw new NullPointerException("level must not be null");
        }
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetPdfua(h.handle, level.id));
        }
        return this;
    }

    /** The PDF/UA level {@link #render()} conforms to; {@link PdfUaLevel#OFF} until {@link #setPdfUa(PdfUaLevel)}. */
    public PdfUaLevel getPdfUa() {
        return PdfUaLevel.ofId(readInt((doc, out) -> Native.get().docGetPdfua(doc, out)));
    }

    /**
     * Encrypts the file {@link #render()} writes with AES-256 (the standard security handler of ISO 32000-2, revision
     * 6): every string and stream is encrypted, with a new random key, salts and IVs at each render, so two renders of
     * one document differ. A document that never calls this, or that calls {@link #clearEncryption()} last, renders
     * in the clear.
     *
     * <p>{@code userPassword} opens the file with the rights of {@code permissions}; {@code ownerPassword} opens it
     * with every right. {@code null} and an empty string both mean the empty password: an empty user password lets
     * anyone open the file (the restrictions still apply), and an empty owner password means the same as the user
     * password. A password is UTF-8 of at most 127 bytes with no control character (C0, DEL or C1) and is used as its
     * bytes. SASLprep (RFC 4013, which ISO 32000-2 asks for) is not implemented: nothing is normalised or mapped, so
     * use printable ASCII for a password that must open in every reader.
     *
     * <p>{@code permissions} is a request, not enforcement: a reader may ignore it, and anyone who has the user
     * password can read the content. The password is the protection. {@link Permission#ACCESSIBILITY} has no effect:
     * PDF 2.0 deprecates the bit and requires every file to set it, so it is always granted, and a set with it and a
     * set without it give the same file. The permissions are <em>restricted</em> when any of the other seven is
     * missing (all but {@code ACCESSIBILITY} is not restricted).
     *
     * <p>A file that protects nothing is refused, and the earlier setting is kept:
     * <ul>
     *   <li>the user password is empty and the permissions are not restricted: anyone could open the file with every
     *       right;
     *   <li>the permissions are restricted and the owner password is empty, {@code null} or equal to the user
     *       password: whoever opens the file as the user is also the owner, so the restrictions bind nobody (this
     *       includes both passwords empty);
     *   <li>a password has a control character.
     * </ul>
     * An empty or {@code null} user password with a different, non-empty owner password and restricted permissions is
     * valid: anyone can open the file, and only the owner can change or copy it.
     *
     * <p>{@link #render()} then throws {@link PdfException} with code -4 in PDF/A mode ({@link #setPdfa(PdfaLevel)};
     * PDF/A forbids encryption). PDF/UA mode ({@link #setPdfUa(PdfUaLevel)}) is fine with any permissions.
     *
     * @param userPassword the user password, or {@code null} for the empty one
     * @param ownerPassword the owner password, or {@code null} for the empty one
     * @param permissions what the user password allows, for example {@code EnumSet.of(Permission.PRINT)}
     * @throws NullPointerException if {@code permissions} is null or contains null
     * @throws IllegalArgumentException if a password contains a NUL character (a C string would end there and set a
     *     shorter password) or an unpaired surrogate
     * @throws PdfException with code -3 if a password is over 127 bytes of UTF-8, with code -4 for one of the three
     *     refusals above (a control character other than NUL is one); the earlier setting is kept
     */
    public PdfDocument setEncryption(String userPassword, String ownerPassword, Set<Permission> permissions) {
        if (permissions == null) {
            throw new NullPointerException("permissions must not be null");
        }
        int mask = 0;
        for (Permission p : permissions) {
            if (p == null) {
                throw new NullPointerException("permissions must not contain null");
            }
            mask |= p.id;
        }
        return encrypt(userPassword, ownerPassword, mask);
    }

    /**
     * As {@link #setEncryption(String, String, Set)} with every permission ({@link Permission#all()}). The
     * permissions are not restricted, so the user password must not be empty ({@link PdfException} with code -4
     * otherwise: with an empty one anyone could open the file with every right), and both passwords open the file with
     * every right; the password is all that protects it. The owner password may be {@code null}, empty or equal to the
     * user password. Other errors are those of that method.
     */
    public PdfDocument setEncryption(String userPassword, String ownerPassword) {
        return encrypt(userPassword, ownerPassword, Permission.ALL);
    }

    /**
     * Turns encryption off again: {@link #render()} writes the file in the clear, as for a document that never set it.
     * It never fails for a document that is open.
     */
    public PdfDocument clearEncryption() {
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetEncryption(h.handle, Native.ENCRYPT_OFF, MemorySegment.NULL,
                    MemorySegment.NULL, 0));
        }
        return this;
    }

    /**
     * The encryption {@link #render()} applies, as {@link #setEncryption(String, String, Set)} set it: whether it is
     * on, and the permissions exactly as passed ({@link Permission#ACCESSIBILITY} only if it was in the set; it has no
     * effect either way). With encryption off, including after {@link #clearEncryption()}, the permissions are empty.
     * A call that {@code setEncryption} refused leaves the earlier setting readable. The passwords are never
     * returned: a secret the caller supplied is not something this library hands back.
     */
    public EncryptionInfo getEncryption() {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment outLevel = arena.allocate(ValueLayout.JAVA_INT);
            MemorySegment outPermissions = arena.allocate(ValueLayout.JAVA_INT);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docGetEncryption(h.handle, outLevel, outPermissions));
            }
            return new EncryptionInfo(outLevel.get(ValueLayout.JAVA_INT, 0) != Native.ENCRYPT_OFF,
                    Permission.ofMask(outPermissions.get(ValueLayout.JAVA_INT, 0)));
        }
    }

    private PdfDocument encrypt(String userPassword, String ownerPassword, int permissions) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment user = password(arena, userPassword, "userPassword");
            MemorySegment owner = password(arena, ownerPassword, "ownerPassword");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docSetEncryption(h.handle, Native.ENCRYPT_AES256, user, owner,
                        permissions));
            }
        }
        return this;
    }

    /**
     * NULL for null, else the NUL-terminated UTF-8 of {@code s}. A NUL is refused, because a C string ends there and
     * the native side would set the password before it. An unpaired surrogate is refused too: {@link #utf8} would
     * turn it into {@code ?}, and a different password would be set.
     */
    private static MemorySegment password(Arena arena, String s, String name) {
        if (s == null) {
            return MemorySegment.NULL;
        }
        if (s.indexOf('\0') >= 0) {
            throw new IllegalArgumentException(name + " must not contain NUL characters");
        }
        byte[] bytes = strictUtf8(s, name);
        MemorySegment c = arena.allocate(bytes.length + 1L);
        MemorySegment.copy(bytes, 0, c, ValueLayout.JAVA_BYTE, 0, bytes.length);
        c.set(ValueLayout.JAVA_BYTE, bytes.length, (byte) 0);
        return c;
    }

    /**
     * Makes the most recently added text block a heading of level 1 to 6 (default: a paragraph). Under PDF/UA the
     * first heading must be level 1 and a level may not skip.
     *
     * @throws PdfException with code -3 if {@code level} is outside 1 to 6, there is no block, the block is not text
     *     or it already has a role
     */
    public PdfDocument headingLast(int level) {
        try (Hold h = hold()) {
            PdfException.check(Native.get().docHeadingLast(h.handle, level));
        }
        return this;
    }

    /**
     * Gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8 without control
     * characters other than TAB, LF and CR.
     *
     * @throws NullPointerException if {@code text} is null
     * @throws IllegalArgumentException if {@code text} contains a NUL character
     * @throws PdfException with code -3 if the text is rejected, there is no block, the block is not an image or an
     *     SVG, or it already has a role
     */
    public PdfDocument altLast(String text) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment c = utf8(arena, text, "text");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAltLast(h.handle, c));
            }
        }
        return this;
    }

    /**
     * Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by assistive
     * technology.
     *
     * @throws PdfException with code -3 if there is no block, the block is not an image, an SVG or text, or it
     *     already has a role
     */
    public PdfDocument artifactLast() {
        try (Hold h = hold()) {
            PdfException.check(Native.get().docArtifactLast(h.handle));
        }
        return this;
    }

    /**
     * Annotates the most recently added block. {@code contents} is the annotation's text, 1 to 4096 bytes.
     * {@link PdfAnnotKind#HIGHLIGHT}, {@link PdfAnnotKind#UNDERLINE} and {@link PdfAnnotKind#STRIKEOUT} mark every
     * line of a text block; {@link PdfAnnotKind#NOTE} goes on a text, image or SVG block. A block carries at most one
     * annotation of each kind and may also be a link.
     *
     * @throws NullPointerException if {@code kind} or {@code contents} is null
     * @throws IllegalArgumentException if {@code contents} contains a NUL character
     * @throws PdfException with code -3 if the text is rejected, there is no block, the block is not one the kind
     *     applies to, or it already has an annotation of this kind; the document is unchanged
     */
    public PdfDocument annotateLast(PdfAnnotKind kind, String contents) {
        if (kind == null) {
            throw new NullPointerException("kind must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment c = utf8(arena, contents, "contents");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAnnotateLast(h.handle, kind.id, c));
            }
        }
        return this;
    }

    private static MemorySegment utf8OrNull(Arena arena, String s, String name) {
        return s == null ? MemorySegment.NULL : utf8(arena, s, name);
    }

    /** A 200 by 20 pt text field, as {@link #addTextField(String, String, float, float, FieldOptions)} with no options. */
    public PdfDocument addTextField(String name, String value) {
        return addTextField(name, value, 200f, 20f, FieldOptions.none());
    }

    /**
     * Adds a text field holding {@code value} (null: empty) as a block at the left margin, {@code width} by
     * {@code height} points (8 to 495 by 8 to 700). The field rules (the name: 1 to 128 printable ASCII bytes without
     * '.', unique in the document; sizes; value; tooltip) are checked by {@link #render()}, which throws
     * {@link PdfException} with code -4 naming the block. PDF/UA mode needs a tooltip and refuses text fields; PDF/A
     * mode refuses every field.
     *
     * @throws NullPointerException if {@code name} or {@code options} is null
     * @throws IllegalArgumentException if a string contains a NUL character
     * @throws PdfException with code -3 if a size is not finite and above 0, or {@code options} sets a flag the
     *     field does not take
     */
    public PdfDocument addTextField(String name, String value, float width, float height, FieldOptions options) {
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            MemorySegment v = utf8OrNull(arena, value, "value");
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddTextField(h.handle, n, v, width, height, options.flags(), t));
            }
        }
        return this;
    }

    /** A 14 pt check box, as {@link #addCheckbox(String, boolean, float, FieldOptions)} with no options. */
    public PdfDocument addCheckbox(String name, boolean checked) {
        return addCheckbox(name, checked, 14f, FieldOptions.none());
    }

    /**
     * Adds a check box as a block, a square of {@code size} points (8 to 100), ticked if {@code checked}. Errors as
     * for {@link #addTextField(String, String, float, float, FieldOptions)}.
     */
    public PdfDocument addCheckbox(String name, boolean checked, float size, FieldOptions options) {
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddCheckbox(h.handle, n, checked ? 1 : 0, size, options.flags(), t));
            }
        }
        return this;
    }

    /** A 14 pt radio button, as {@link #addRadio(String, String, boolean, float, FieldOptions)} with no options. */
    public PdfDocument addRadio(String group, String exportValue, boolean selected) {
        return addRadio(group, exportValue, selected, 14f, FieldOptions.none());
    }

    /**
     * Adds one radio button of the group {@code group} (the field's name) as a block, a square of {@code size}
     * points (8 to 100), on if {@code selected}. {@code exportValue} is the group's value when this button is on
     * (1 to 64 printable ASCII bytes without '/', unique in the group). Add the buttons of a group one after the
     * other; at most one is selected. Errors as for
     * {@link #addTextField(String, String, float, float, FieldOptions)}.
     */
    public PdfDocument addRadio(String group, String exportValue, boolean selected, float size, FieldOptions options) {
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment g = utf8(arena, group, "group");
            MemorySegment e = utf8(arena, exportValue, "exportValue");
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddRadio(h.handle, g, e, selected ? 1 : 0, size, options.flags(), t));
            }
        }
        return this;
    }

    /** A 200 by 20 pt drop-down, as {@link #addDropdown(String, List, int, float, float, FieldOptions)} with no options. */
    public PdfDocument addDropdown(String name, List<String> choices, int selected) {
        return addDropdown(name, choices, selected, 200f, 20f, FieldOptions.none());
    }

    /**
     * Adds a drop-down of {@code choices} (1 to 256 strings of 1 to 256 bytes) as a block. {@code selected} is the
     * index of the chosen choice, or -1 for none (an empty {@link OptionalInt} in
     * {@link #addDropdown(String, List, OptionalInt, float, float, FieldOptions)} says the same without the number);
     * another negative value throws {@link PdfException} with code -3, and one past the choices is reported by
     * {@link #render()} (code -4). Errors as for
     * {@link #addTextField(String, String, float, float, FieldOptions)}.
     */
    public PdfDocument addDropdown(String name, List<String> choices, int selected, float width, float height,
            FieldOptions options) {
        if (choices == null) {
            throw new NullPointerException("choices must not be null");
        }
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            String[] items = choices.toArray(new String[0]);
            MemorySegment array = cellArray(arena, items);
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddDropdown(h.handle, n, array, items.length, selected, width,
                        height, options.flags(), t));
            }
        }
        return this;
    }

    /**
     * A 200 by 20 pt drop-down, as {@link #addDropdown(String, List, OptionalInt, float, float, FieldOptions)} with no
     * options.
     */
    public PdfDocument addDropdown(String name, List<String> choices, OptionalInt selected) {
        return addDropdown(name, choices, selected, 200f, 20f, FieldOptions.none());
    }

    /**
     * As {@link #addDropdown(String, List, int, float, float, FieldOptions)}, with the chosen index as an
     * {@link OptionalInt}: an empty one selects nothing, so no sentinel is needed. A present index must not be negative
     * (one past the choices is still reported by {@link #render()}, code -4).
     *
     * @throws NullPointerException if {@code selected} is null, or as for the other overload
     * @throws IllegalArgumentException if {@code selected} holds a negative index, or as for the other overload
     */
    public PdfDocument addDropdown(String name, List<String> choices, OptionalInt selected, float width, float height,
            FieldOptions options) {
        if (selected == null) {
            throw new NullPointerException("selected must not be null");
        }
        return addDropdown(name, choices, selected.isPresent() ? unsigned(selected.getAsInt(), "selected") : -1, width,
                height, options);
    }

    /** A 200 by 80 pt list box, as {@link #addListbox(String, List, List, float, float, FieldOptions)} with no options. */
    public PdfDocument addListbox(String name, List<String> choices, List<Integer> selected) {
        return addListbox(name, choices, selected, 200f, 80f, FieldOptions.none());
    }

    /**
     * Adds a list box of {@code choices} (1 to 256 strings of 1 to 256 bytes) as a block. {@code selected} holds the
     * indexes of the chosen choices (empty for none); a negative index throws {@link PdfException} with code -3,
     * while an index past the choices, a repeated one, or several without {@link FieldOptions#multiSelect()} are
     * reported by {@link #render()} (code -4). Errors as for
     * {@link #addTextField(String, String, float, float, FieldOptions)}.
     *
     * @throws NullPointerException if {@code choices}, {@code selected} (or one of its items) or {@code options} is
     *     null
     */
    public PdfDocument addListbox(String name, List<String> choices, List<Integer> selected, float width,
            float height, FieldOptions options) {
        if (choices == null) {
            throw new NullPointerException("choices must not be null");
        }
        if (selected == null) {
            throw new NullPointerException("selected must not be null");
        }
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            String[] items = choices.toArray(new String[0]);
            MemorySegment array = cellArray(arena, items);
            MemorySegment chosen = MemorySegment.NULL;
            if (!selected.isEmpty()) {
                chosen = arena.allocate(MemoryLayout.sequenceLayout(selected.size(), ValueLayout.JAVA_INT));
                int i = 0;
                for (Integer index : selected) {
                    if (index == null) {
                        throw new NullPointerException("selected must not contain null");
                    }
                    chosen.setAtIndex(ValueLayout.JAVA_INT, i++, index);
                }
            }
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddListbox(h.handle, n, array, items.length, chosen,
                        selected.size(), width, height, options.flags(), t));
            }
        }
        return this;
    }

    /** A 120 by 24 pt push button, as {@link #addPushButton(String, String, ButtonAction, String, float, float, FieldOptions)} with no options. */
    public PdfDocument addPushButton(String name, String caption, ButtonAction action, String target) {
        return addPushButton(name, caption, action, target, 120f, 24f, FieldOptions.none());
    }

    /**
     * Adds a push button with {@code caption} (1 to 128 bytes, drawn in Helvetica) as a block. {@code target} is the
     * address of {@link ButtonAction#SUBMIT} (http or https) or {@link ButtonAction#URI} (http, https or mailto), and
     * must be null for {@link ButtonAction#NONE} and {@link ButtonAction#RESET}. A target given to NONE or RESET
     * throws {@link PdfException} with code -3; none given to SUBMIT or URI throws it with code -1. A bad address or
     * caption is reported by {@link #render()} (code -4). Errors as for
     * {@link #addTextField(String, String, float, float, FieldOptions)}.
     *
     * @throws NullPointerException if {@code action} or {@code options} is null
     */
    public PdfDocument addPushButton(String name, String caption, ButtonAction action, String target, float width,
            float height, FieldOptions options) {
        if (action == null) {
            throw new NullPointerException("action must not be null");
        }
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            MemorySegment c = utf8(arena, caption, "caption");
            MemorySegment g = utf8OrNull(arena, target, "target");
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddPushButton(h.handle, n, c, action.id, g, width, height,
                        options.flags(), t));
            }
        }
        return this;
    }

    /** A 200 by 50 pt signature field, as {@link #addSignatureField(String, float, float, FieldOptions)} with no options. */
    public PdfDocument addSignatureField(String name) {
        return addSignatureField(name, 200f, 50f, FieldOptions.none());
    }

    /**
     * Adds an empty signature field, {@code width} by {@code height} points, as a block. Errors as for
     * {@link #addTextField(String, String, float, float, FieldOptions)}.
     */
    public PdfDocument addSignatureField(String name, float width, float height, FieldOptions options) {
        if (options == null) {
            throw new NullPointerException("options must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            MemorySegment t = utf8OrNull(arena, options.tooltip(), "tooltip");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddSignatureField(h.handle, n, width, height, options.flags(), t));
            }
        }
        return this;
    }

    /**
     * Sets the creation date (the PDF {@code /CreationDate} and {@code xmp:CreateDate}), or clears it with
     * {@code null}. Fractional seconds are truncated, not rounded, and an offset with a seconds part is cut toward
     * zero to whole minutes while keeping the same instant. A zero offset is written as {@code Z}. A year outside 1 to
     * 9999 is not special-cased: the native library rejects it. {@link #getCreated()} reads it back.
     *
     * @throws PdfException with code -3 if the date is rejected; the old value is kept
     */
    public PdfDocument setCreated(OffsetDateTime created) {
        return setMetadata(MetadataField.CREATED, iso8601(created));
    }

    /**
     * The creation date, with the offset it was set with ({@code +08:00} stays {@code +08:00}; a zero offset reads as
     * {@code Z}). The fractions of a second were cut off by {@link #setCreated}.
     *
     * @return the date, or {@code null} if none is set
     */
    public OffsetDateTime getCreated() {
        return date(MetadataField.CREATED);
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

    /** The modification date, as {@link #getCreated()} reads the creation date; {@code null} if none is set. */
    public OffsetDateTime getModified() {
        return date(MetadataField.MODIFIED);
    }

    private OffsetDateTime date(MetadataField field) {
        String iso = getMetadata(field);
        return iso == null ? null : OffsetDateTime.parse(iso);
    }

    /**
     * Sets, or clears, the text of one header or footer slot. Call it before {@link #render()}; a document whose slots
     * are all empty renders without header and footer. {@code null} or an empty string clears the slot.
     *
     * <p>A text is at most 1024 bytes of UTF-8 and has no control character other than TAB (drawn as a space). It may
     * hold {@code {page}} (the page number), {@code {pages}} (the number of the last page: first page number plus the
     * page count minus 1), {@code {{} and {@code }}} (a literal brace); any other brace is rejected.
     * {@link #render()} throws {@link PdfException} with code -4 if the slots of a band overlap on some page or one is
     * wider than the text width (495 pt by default).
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
     * Reads the text of one header or footer slot as {@link #setPageText(PageSlot, String)} set it, with {@code {page}},
     * {@code {pages}}, {@code {{} and {@code }}} as written, not expanded.
     *
     * @return the text, or {@code null} if the slot is empty
     * @throws NullPointerException if {@code slot} is null
     */
    public String getPageText(PageSlot slot) {
        if (slot == null) {
            throw new NullPointerException("slot must not be null");
        }
        return readText((doc, data, len) -> Native.get().docGetPageText(doc, slot.id, data, len));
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
     * Reads the font and the size of the header or footer band (Helvetica, 9 pt until
     * {@link #setPageBandStyle(PageBand, Font, float)} or {@link #setPageBandStyle(PageBand, CustomFont, float)}
     * changes it). The font is what those methods took: a {@link Font}, or the same {@link CustomFont} object
     * {@link #addFont(byte[])} returned.
     *
     * @throws NullPointerException if {@code band} is null
     */
    public BandStyle getPageBandStyle(PageBand band) {
        if (band == null) {
            throw new NullPointerException("band must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment outFont = arena.allocate(ValueLayout.JAVA_INT);
            MemorySegment outSize = arena.allocate(ValueLayout.JAVA_FLOAT);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docGetPageBandStyle(h.handle, band.id, outFont, outSize));
                int code = outFont.get(ValueLayout.JAVA_INT, 0);
                Font builtIn = Font.ofCode(code);
                return new BandStyle(builtIn != null ? builtIn : fonts.get(code),
                        outSize.get(ValueLayout.JAVA_FLOAT, 0));
            }
        }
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

    /** The page numbering {@link #setPageNumbering(long, boolean)} set: first page number 1, no page skipped, until then. */
    public PageNumbering getPageNumbering() {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment outFirst = arena.allocate(ValueLayout.JAVA_INT);
            MemorySegment outSkip = arena.allocate(ValueLayout.JAVA_INT);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docGetPageNumbering(h.handle, outFirst, outSkip));
            }
            return new PageNumbering(Integer.toUnsignedLong(outFirst.get(ValueLayout.JAVA_INT, 0)),
                    outSkip.get(ValueLayout.JAVA_INT, 0) != 0);
        }
    }

    /**
     * Sets the page size and the margins, all in points (1/72 inch). The default is A4, 595 x 842, with 50 points of
     * margin on every side. Call it before {@link #addHtml}, which sizes tables to the text width when the HTML is
     * added; a document that never calls it renders as it always did. Every page gets the size as its
     * {@code /MediaBox}.
     *
     * @param width 72 to 14400
     * @param height 72 to 14400
     * @param marginTop 0 or more, finite
     * @param marginRight 0 or more, finite
     * @param marginBottom 0 or more, finite
     * @param marginLeft 0 or more, finite
     * @throws PdfException with code -3 if a value is outside its range or NaN, or the text area (the page less the
     *     margins) would be under 36 points wide or tall; the old page is kept
     */
    public PdfDocument setPage(float width, float height, float marginTop, float marginRight, float marginBottom,
            float marginLeft) {
        try (Hold h = hold()) {
            PdfException.check(Native.get().docSetPage(h.handle, width, height, marginTop, marginRight, marginBottom,
                    marginLeft));
        }
        return this;
    }

    /** The page size and the margins, in points: A4 with 50 points of margin until {@link #setPage} changes them. */
    public PageSetup getPage() {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = arena.allocate(MemoryLayout.sequenceLayout(6, ValueLayout.JAVA_FLOAT));
            try (Hold h = hold()) {
                PdfException.check(Native.get().docGetPage(h.handle, out.asSlice(0, 4), out.asSlice(4, 4),
                        out.asSlice(8, 4), out.asSlice(12, 4), out.asSlice(16, 4), out.asSlice(20, 4)));
            }
            return new PageSetup(out.getAtIndex(ValueLayout.JAVA_FLOAT, 0), out.getAtIndex(ValueLayout.JAVA_FLOAT, 1),
                    out.getAtIndex(ValueLayout.JAVA_FLOAT, 2), out.getAtIndex(ValueLayout.JAVA_FLOAT, 3),
                    out.getAtIndex(ValueLayout.JAVA_FLOAT, 4), out.getAtIndex(ValueLayout.JAVA_FLOAT, 5));
        }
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
     * Makes the most recently added text, image or SVG block a link to an external URI. A block takes one link.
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
     * Makes the most recently added text, image or SVG block a link to an anchor added with {@link #addAnchor(String)},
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
                CustomFont font = new CustomFont(this, out.get(ValueLayout.JAVA_INT, 0));
                fonts.put(font.code(), font);
                return font;
            }
        }
    }

    /**
     * The PostScript name of a built-in face: {@code Helvetica}, {@code Helvetica-Bold}, {@code Courier} or
     * {@code Courier-Bold}.
     *
     * @throws NullPointerException if {@code font} is null
     */
    public String fontName(Font font) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        return fontName(font.code);
    }

    /**
     * The PostScript name a font from {@link #addFont(byte[])} declares, cut to the characters {@code A-Z a-z 0-9 _ -}
     * and 40 of them, or {@code Embedded} if none is left. The font must belong to this document, otherwise
     * {@link IllegalArgumentException} is thrown.
     *
     * @throws NullPointerException if {@code font} is null
     */
    public String fontName(CustomFont font) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        return fontName(font.code());
    }

    private String fontName(int fontCode) {
        return readText((doc, data, len) -> Native.get().docFontName(doc, fontCode, data, len));
    }

    /**
     * Gives a font from {@link #addFont(byte[])} a name that the CSS {@code font-family} of
     * {@link #addHtml(String, boolean)} can use: 1 to 64 characters without control characters, commas, quotes or
     * backslashes. Names compare without regard to ASCII case or to runs of white space; a regular and a bold face of
     * one family are two names, {@code Name} and {@code Name Bold}. The font must belong to this document, otherwise
     * {@link IllegalArgumentException} is thrown before anything is changed.
     *
     * @throws NullPointerException if {@code name} or {@code font} is null
     * @throws PdfException with code -3 for a bad name, a name already taken or more than 256 names; nothing changes
     */
    public PdfDocument nameFont(String name, CustomFont font) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment n = utf8(arena, name, "name");
            try (Hold h = hold()) {
                PdfException.check(Native.get().docNameFont(h.handle, n, font.code()));
            }
        }
        return this;
    }

    /** Adds 12 pt Helvetica text. */
    public PdfDocument addText(String text) {
        return addText(text, Font.HELVETICA, 12f);
    }

    /**
     * The width in points of {@code text} on one line in a built-in face: the sum of the advance widths of its
     * characters times {@code size / 1000}. Text is measured as {@link #addText(String, Font, float)} draws it, in
     * WinAnsi: printable ASCII and U+00A0 to U+00FF are themselves, and every other character (a control character,
     * a newline included, U+0080 to U+009F, the euro sign, curly quotes, Cyrillic, CJK, an emoji) is drawn and
     * measured as {@code ?}, once per Unicode character. There is no kerning and no wrapping; the empty string is 0.
     * The result is a {@code float}, so compare it with a tolerance.
     *
     * @param size above 0 and finite
     * @throws NullPointerException if {@code text} or {@code font} is null
     * @throws IllegalArgumentException if {@code text} contains a NUL character
     * @throws PdfException with code -3 if {@code size} is not finite and above 0, or so large that the width is not
     *     finite
     */
    public float textWidth(String text, Font font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        return textWidth(text, font.code, size);
    }

    /**
     * The width in points of {@code text} on one line in a font from {@link #addFont(byte[])}: the sum of the glyph
     * advances times {@code size / 1000}, where a character the font has no glyph for counts as glyph 0 (as it is
     * drawn) and none counts for less than 1/1000 em. The font must belong to this document, otherwise
     * {@link IllegalArgumentException} is thrown. Errors as for {@link #textWidth(String, Font, float)}.
     */
    public float textWidth(String text, CustomFont font, float size) {
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        return textWidth(text, font.code(), size);
    }

    /** The width of {@code text} in 12 pt Helvetica, as {@link #addText(String)} draws it. */
    public float textWidth(String text) {
        return textWidth(text, Font.HELVETICA, 12f);
    }

    private float textWidth(String text, int fontCode, float size) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment utf8 = utf8(arena, text, "text");
            MemorySegment out = arena.allocate(ValueLayout.JAVA_FLOAT);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docTextWidth(h.handle, utf8, fontCode, size, out));
            }
            return out.get(ValueLayout.JAVA_FLOAT, 0);
        }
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

    /**
     * Adds a PNG, {@code widthPt} points wide; the height follows its aspect ratio. Any colour type and bit depth is
     * accepted. An alpha channel or a {@code tRNS} chunk becomes a soft mask. The bytes are copied.
     *
     * @throws NullPointerException if {@code png} is null
     * @throws PdfException with code -3 if {@code widthPt} is not finite and above 0, with code -4 for a file that
     *     is not a PNG the engine can read, or that would decode to more than {@link Limit#CONTENT_BYTES} leaves
     *     after the image data the document already holds (refused before it is inflated)
     */
    public PdfDocument addPng(byte[] png, float widthPt) {
        if (png == null) {
            throw new NullPointerException("png must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, png);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddImagePng(h.handle, data, png.length, widthPt));
            }
        }
        return this;
    }

    /**
     * Adds an SVG as vector graphics, {@code widthPt} points wide; the height follows its aspect ratio. {@code svg}
     * is UTF-8 SVG text and is copied. It is parsed now: a document outside the supported subset (see the README),
     * malformed XML or one over the limits throws {@link PdfException} with code -4 whose message has the line and
     * the feature, and the document is unchanged. So does an SVG that would take all the SVGs of the document past
     * a document-wide total (see the README), with the total in the message and no line.
     *
     * @throws NullPointerException if {@code svg} is null
     * @throws PdfException with code -3 if {@code widthPt} is not finite and above 0, with code -4 for a rejected SVG
     */
    public PdfDocument addSvg(byte[] svg, float widthPt) {
        if (svg == null) {
            throw new NullPointerException("svg must not be null");
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, svg);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddSvg(h.handle, data, svg.length, widthPt));
            }
        }
        return this;
    }

    /**
     * As {@link #addSvg(byte[], float)} for SVG text in a string, encoded as UTF-8.
     *
     * @throws NullPointerException if {@code svg} is null
     * @throws IllegalArgumentException if {@code svg} has an unpaired surrogate
     */
    public PdfDocument addSvg(String svg, float widthPt) {
        if (svg == null) {
            throw new NullPointerException("svg must not be null");
        }
        return addSvg(strictUtf8(svg, "svg"), widthPt);
    }

    /**
     * Parses a page or fragment of HTML and appends its blocks, in order, without bookmarks. See
     * {@link #addHtml(String, boolean)}.
     */
    public PdfDocument addHtml(String html) {
        return addHtml(html, false);
    }

    /**
     * Parses a page or fragment of HTML and appends its blocks, in order: headings, paragraphs, lists, tables, links
     * and the rest of the documented subset of HTML and CSS (see the README). {@code html} is encoded as UTF-8 and
     * copied; at most 16 MiB of it. Anything outside the subset, and any HTML over 16 MiB, throws
     * {@link PdfException} with code -4 whose message names it and its line, and the document is unchanged. With
     * {@code bookmarks} each heading {@code h1} to {@code h6} also gets a bookmark. The page may name fonts added with
     * {@link #nameFont(String, CustomFont)} in {@code font-family}.
     *
     * @throws NullPointerException if {@code html} is null
     * @throws IllegalArgumentException if {@code html} has an unpaired surrogate
     */
    public PdfDocument addHtml(String html, boolean bookmarks) {
        if (html == null) {
            throw new NullPointerException("html must not be null");
        }
        byte[] bytes = strictUtf8(html, "html");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocateFrom(ValueLayout.JAVA_BYTE, bytes);
            try (Hold h = hold()) {
                PdfException.check(Native.get().docAddHtml(h.handle, data, bytes.length,
                        bookmarks ? Native.HTML_BOOKMARKS : 0));
            }
        }
        return this;
    }

    private static byte[] strictUtf8(String s, String name) {
        ByteBuffer encoded;
        try {
            encoded = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(s));
        } catch (CharacterCodingException e) {
            throw new IllegalArgumentException(name + " must not contain an unpaired surrogate", e);
        }
        byte[] data = new byte[encoded.remaining()];
        encoded.get(data);
        return data;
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

    /**
     * Copies the table into the document, set in {@code font} (from {@link #addFont(byte[])}) for the header and the
     * body; the caller still owns {@code table}. Widths come from the font's advances. An added font is one face, so
     * the header is not bold: its grey shading marks it. The font must belong to this document, otherwise
     * {@link IllegalArgumentException} is thrown before anything is added.
     *
     * @throws NullPointerException if {@code table} or {@code font} is null
     */
    public PdfDocument addTable(PdfTable table, CustomFont font) {
        if (table == null) {
            throw new NullPointerException("table must not be null");
        }
        if (font == null) {
            throw new NullPointerException("font must not be null");
        }
        if (font.owner() != this) {
            throw new IllegalArgumentException("font belongs to a different PdfDocument");
        }
        try (Hold d = hold(); Hold t = table.hold()) {
            PdfException.check(Native.get().docAddTableWithFont(d.handle, t.handle, font.code()));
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

    private interface IntReader {
        int read(MemorySegment doc, MemorySegment out);
    }

    private int readInt(IntReader reader) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = arena.allocate(ValueLayout.JAVA_INT);
            try (Hold h = hold()) {
                PdfException.check(reader.read(h.handle, out));
            }
            return out.get(ValueLayout.JAVA_INT, 0);
        }
    }

    private interface TextReader {
        int read(MemorySegment doc, MemorySegment outData, MemorySegment outLen);
    }

    /**
     * A text value of the native library: UTF-8 followed by one NUL, with the NUL counted in the length, or NULL and 0
     * for a value that is not set (null). The buffer is copied, then released once with the length the call returned.
     */
    private String readText(TextReader reader) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment outData = arena.allocate(ValueLayout.ADDRESS);
            MemorySegment outLen = arena.allocate(ValueLayout.JAVA_LONG);
            try (Hold h = hold()) {
                PdfException.check(reader.read(h.handle, outData, outLen));
            }
            MemorySegment data = outData.get(ValueLayout.ADDRESS, 0);
            long len = outLen.get(ValueLayout.JAVA_LONG, 0);
            try {
                return data.equals(MemorySegment.NULL)
                        ? null
                        : new String(data.reinterpret(len - 1).toArray(ValueLayout.JAVA_BYTE), StandardCharsets.UTF_8);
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
