package io.github.patcsy88.pdfgen;

/**
 * What the form field methods of {@link PdfDocument} share: whether the field is required or read-only, whether a
 * text field is multi-line, and its tooltip. Immutable; start from {@link #none()} and chain, for example
 * {@code FieldOptions.none().required().tooltip("Your name")}. {@link #multiline()} applies to text fields only: any
 * other field with it set throws {@link PdfException} with code -3, and so does {@link #multiSelect()} on any field
 * but a list box.
 */
public final class FieldOptions {
    private static final FieldOptions NONE = new FieldOptions(0, null);

    private final int flags;
    private final String tooltip;

    private FieldOptions(int flags, String tooltip) {
        this.flags = flags;
        this.tooltip = tooltip;
    }

    /** No flags and no tooltip. */
    public static FieldOptions none() {
        return NONE;
    }

    /** The viewer must have the field filled in. */
    public FieldOptions required() {
        return new FieldOptions(flags | 1, tooltip);
    }

    /** The viewer does not let the user change the field. */
    public FieldOptions readOnly() {
        return new FieldOptions(flags | 2, tooltip);
    }

    /** A text field takes several lines. */
    public FieldOptions multiline() {
        return new FieldOptions(flags | 4, tooltip);
    }

    /** A list box allows several selected entries. */
    public FieldOptions multiSelect() {
        return new FieldOptions(flags | 8, tooltip);
    }

    /**
     * A description for assistive technology, 1 to 256 bytes (checked when the document is rendered); null for none.
     * PDF/UA mode needs one.
     */
    public FieldOptions tooltip(String text) {
        return new FieldOptions(flags, text);
    }

    int flags() {
        return flags;
    }

    String tooltip() {
        return tooltip;
    }
}
