package io.github.patcsy88.pdfgen;

/** What a push button of {@link PdfDocument#addPushButton} does. The ids match the C ABI {@code PDFGEN_BUTTON_*} values. */
public enum ButtonAction {
    /** Nothing; no target. */
    NONE(0),
    /** Sends the form values to the target, an http or https address. */
    SUBMIT(1),
    /** Resets the form; no target. */
    RESET(2),
    /** Opens the target, an http, https or mailto address. */
    URI(3);

    final int id;

    ButtonAction(int id) {
        this.id = id;
    }
}
