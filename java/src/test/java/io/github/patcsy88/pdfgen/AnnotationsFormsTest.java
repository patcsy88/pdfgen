package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.gradient;
import static io.github.patcsy88.pdfgen.Support.qdf;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.List;
import java.util.OptionalInt;
import java.util.function.Consumer;
import org.testng.annotations.Test;

public class AnnotationsFormsTest {
    private static PdfException code(int code, Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), code);
        assertFalse(e.getMessage().isEmpty());
        return e;
    }

    private static String renderFails(Consumer<PdfDocument> build) {
        try (PdfDocument doc = new PdfDocument()) {
            build.accept(doc);
            return code(Native.ERR_CORE, doc::render).getMessage();
        }
    }

    @Test
    public void annotatedBlocksAndAFormRenderAndPassQpdf() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("A marked paragraph.").linkLastToUri("https://example.com/a");
            for (PdfAnnotKind kind : PdfAnnotKind.values()) {
                assertSame(doc.annotateLast(kind, "comment"), doc);
            }
            doc.addRawImage(2, 2, 3, gradient(2, 2, 3), 40f).annotateLast(PdfAnnotKind.NOTE, "an image note");
            doc.addTextField("full_name", "Ann", 200f, 20f, FieldOptions.none().required().tooltip("Your name"));
            doc.addTextField("notes", "a\nb", 300f, 60f, FieldOptions.none().multiline().readOnly());
            assertSame(doc.addCheckbox("agree", true), doc);
            doc.addRadio("size", "small", false).addRadio("size", "large", true);
            doc.addDropdown("colour", List.of("red", "green", "blue"), 1, 150f, 20f, FieldOptions.none());
            String text = qdf(checked("annotations-form.pdf", doc.render()));
            for (String needle : new String[] {"/Subtype /Highlight", "/Subtype /Underline", "/Subtype /StrikeOut",
                    "/Subtype /Text", "/AcroForm", "/TU (Your name)", "/V /large"}) {
                assertTrue(text.contains(needle), needle);
            }
            for (String name : new String[] {"full_name", "notes", "agree", "size", "colour"}) {
                assertTrue(text.contains("/T (" + name + ")"), name);
            }
            assertEquals(text.split("/Subtype /Widget", -1).length - 1, 6);
        }
    }

    @Test
    public void refusedAnnotationsRaiseWithAbiCodeAndLeaveTheDocumentUnchanged() {
        try (PdfDocument doc = new PdfDocument()) {
            PdfException e = code(Native.ERR_ARG, () -> doc.annotateLast(PdfAnnotKind.NOTE, "n")); // no block
            assertTrue(e.getMessage().contains("bad annotation"), e.getMessage());
            doc.addText("x");
            byte[] before = doc.render();
            code(Native.ERR_ARG, () -> doc.annotateLast(PdfAnnotKind.HIGHLIGHT, ""));
            code(Native.ERR_ARG, () -> doc.annotateLast(PdfAnnotKind.HIGHLIGHT, "x".repeat(4097)));
            assertTrue(Arrays.equals(doc.render(), before));
            doc.annotateLast(PdfAnnotKind.HIGHLIGHT, "once");
            code(Native.ERR_ARG, () -> doc.annotateLast(PdfAnnotKind.HIGHLIGHT, "twice"));
            doc.addRawImage(2, 2, 3, gradient(2, 2, 3), 40f);
            code(Native.ERR_ARG, () -> doc.annotateLast(PdfAnnotKind.UNDERLINE, "x"));
        }
    }

    @Test
    public void fieldSizesFlagsAndIndexesAreCheckedAtOnce() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x");
            byte[] before = doc.render();
            for (float bad : new float[] {0f, -1f, Float.NaN, Float.POSITIVE_INFINITY}) {
                FieldOptions none = FieldOptions.none();
                code(Native.ERR_ARG, () -> doc.addTextField("t", null, bad, 20f, none));
                code(Native.ERR_ARG, () -> doc.addTextField("t", null, 100f, bad, none));
                code(Native.ERR_ARG, () -> doc.addCheckbox("c", false, bad, none));
                code(Native.ERR_ARG, () -> doc.addRadio("g", "a", false, bad, none));
                code(Native.ERR_ARG, () -> doc.addDropdown("d", List.of("a"), -1, bad, 20f, none));
            }
            FieldOptions multiline = FieldOptions.none().multiline();
            code(Native.ERR_ARG, () -> doc.addCheckbox("c", false, 14f, multiline));
            code(Native.ERR_ARG, () -> doc.addRadio("g", "a", false, 14f, multiline));
            code(Native.ERR_ARG, () -> doc.addDropdown("d", List.of("a"), -1, 200f, 20f, multiline));
            code(Native.ERR_ARG, () -> doc.addDropdown("d", List.of("a"), -2));
            code(Native.ERR_ARG, () -> doc.addDropdown("d", List.of("a"), Integer.MIN_VALUE));
            byte[] after = doc.render();
            assertTrue(Arrays.equals(before, after));
            assertFalse(new String(after, StandardCharsets.ISO_8859_1).contains("/AcroForm"));
        }
    }

    @Test
    public void nullAndNulArgumentsAreRejectedBeforeTheNativeCall() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x");
            FieldOptions none = FieldOptions.none();
            expectThrows(NullPointerException.class, () -> doc.annotateLast(null, "n"));
            expectThrows(NullPointerException.class, () -> doc.annotateLast(PdfAnnotKind.NOTE, null));
            expectThrows(IllegalArgumentException.class, () -> doc.annotateLast(PdfAnnotKind.NOTE, "a\0b"));
            expectThrows(NullPointerException.class, () -> doc.addTextField(null, "v"));
            expectThrows(NullPointerException.class, () -> doc.addTextField("t", "v", 100f, 20f, null));
            expectThrows(IllegalArgumentException.class, () -> doc.addTextField("a\0b", null));
            expectThrows(IllegalArgumentException.class, () -> doc.addTextField("t", "v\0"));
            expectThrows(IllegalArgumentException.class, () -> doc.addTextField("t", null, 100f, 20f, none.tooltip("a\0")));
            expectThrows(NullPointerException.class, () -> doc.addCheckbox(null, false));
            expectThrows(NullPointerException.class, () -> doc.addRadio("g", null, false));
            expectThrows(NullPointerException.class, () -> doc.addRadio(null, "a", false));
            expectThrows(NullPointerException.class, () -> doc.addDropdown("d", null, -1));
            expectThrows(NullPointerException.class, () -> doc.addDropdown("d", Arrays.asList("a", null), -1));
            expectThrows(IllegalArgumentException.class, () -> doc.addDropdown("d", List.of("a\0"), -1));
            assertFalse(new String(doc.render(), StandardCharsets.ISO_8859_1).contains("/AcroForm"));
        }
    }

    @Test
    public void fieldRulesAreCheckedByRenderWithTheBlockInTheMessage() {
        String msg = renderFails(d -> d.addTextField("a", null).addCheckbox("a", false));
        assertTrue(msg.contains("bad field"), msg);
        assertTrue(msg.contains("block 1"), msg);
        assertTrue(msg.contains("\"a\""), msg);
        assertTrue(renderFails(d -> d.addTextField("a.b", null)).contains("a.b"));
        assertTrue(renderFails(d -> d.addTextField("t", "a\nb")).contains("single-line"));
        assertTrue(renderFails(d -> d.addDropdown("d", List.of("a"), 1)).contains("out of range"));
        assertTrue(renderFails(d -> d.addDropdown("d", List.of(), -1)).contains("options"));
        assertTrue(renderFails(d -> d.addTextField("t", null, 500f, 20f, FieldOptions.none())).contains("495"));
        assertTrue(renderFails(d -> d.addRadio("g", "a", true).addRadio("g", "b", true)).contains("selected"));
        assertTrue(renderFails(d -> d.addRadio("g", "a", false).addRadio("g", "a", false)).contains("twice"));
    }

    @Test
    public void aDropdownSelectsNothingWithAnEmptyOptionalIntAndNeedsNoSentinel() {
        List<String> colours = List.of("red", "green", "blue");
        byte[] none = Support.render(d -> d.addDropdown("colour", colours, OptionalInt.empty()));
        // The same file as the -1 of the int overload, with and without the size and options.
        assertTrue(Arrays.equals(none, Support.render(d -> d.addDropdown("colour", colours, -1))));
        assertTrue(Arrays.equals(none, Support.render(
                d -> d.addDropdown("colour", colours, OptionalInt.empty(), 200f, 20f, FieldOptions.none()))));
        String noneText = qdf(checked("dropdown-none.pdf", none));
        assertTrue(noneText.contains("/T (colour)"));
        assertFalse(noneText.contains("/V "), "nothing is selected");

        // Index 0 is a choice like any other, and the overloads agree on it.
        byte[] first = Support.render(d -> d.addDropdown("colour", colours, OptionalInt.of(0)));
        assertTrue(qdf(checked("dropdown-first.pdf", first)).contains("/V (red)"));
        assertTrue(Arrays.equals(first, Support.render(d -> d.addDropdown("colour", colours, 0))));
        byte[] second = Support.render(d -> d.addDropdown("colour", colours, OptionalInt.of(1)));
        assertTrue(qdf(checked("dropdown-second.pdf", second)).contains("/V (green)"));

        try (PdfDocument doc = new PdfDocument()) {
            // Only the empty OptionalInt means none: a present negative index is a caller error, never a quiet -1.
            expectThrows(IllegalArgumentException.class, () -> doc.addDropdown("d", colours, OptionalInt.of(-1)));
            expectThrows(IllegalArgumentException.class,
                    () -> doc.addDropdown("d", colours, OptionalInt.of(Integer.MIN_VALUE)));
            expectThrows(NullPointerException.class, () -> doc.addDropdown("d", colours, (OptionalInt) null));
            assertFalse(new String(doc.addText("x").render(), StandardCharsets.ISO_8859_1).contains("/AcroForm"));
        }
        // One past the choices is the render error of the int overload.
        assertTrue(renderFails(d -> d.addDropdown("d", List.of("a"), OptionalInt.of(1))).contains("out of range"));
    }

    @Test
    public void aPdfAFileRefusesFields() {
        String msg = renderFails(d -> d.addCheckbox("c", false, 14f, FieldOptions.none().tooltip("box"))
                .setPdfa(PdfaLevel.A4));
        assertTrue(msg.contains("Helvetica"), msg);
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        expectThrows(IllegalStateException.class, () -> doc.annotateLast(PdfAnnotKind.NOTE, "n"));
        expectThrows(IllegalStateException.class, () -> doc.addTextField("t", null));
        expectThrows(IllegalStateException.class, () -> doc.addCheckbox("c", false));
        expectThrows(IllegalStateException.class, () -> doc.addRadio("g", "a", false));
        expectThrows(IllegalStateException.class, () -> doc.addDropdown("d", List.of("a"), -1));
    }
}
