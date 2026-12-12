package io.github.patcsy88.pdfgen;

/** The twelve built-in faces. {@code code} matches the C ABI font codes. */
public enum Font {
    HELVETICA(0),
    HELVETICA_BOLD(1),
    COURIER(2),
    COURIER_BOLD(3),
    HELVETICA_OBLIQUE(4),
    HELVETICA_BOLD_OBLIQUE(5),
    COURIER_OBLIQUE(6),
    COURIER_BOLD_OBLIQUE(7),
    TIMES_ROMAN(8),
    TIMES_BOLD(9),
    TIMES_ITALIC(10),
    TIMES_BOLD_ITALIC(11);

    final int code;

    Font(int code) {
        this.code = code;
    }

    /** The face of a built-in code, or null for a code that is not one (an added font's). */
    static Font ofCode(int code) {
        for (Font f : values()) {
            if (f.code == code) {
                return f;
            }
        }
        return null;
    }
}
