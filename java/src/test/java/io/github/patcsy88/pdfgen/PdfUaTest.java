package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.contains;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import org.testng.annotations.Test;

/** PDF/UA-2: tagged output, the block roles and their errors. */
public class PdfUaTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();
    private static final byte[] PIXELS = {10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120};

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    private static PdfDocument ua() {
        PdfDocument doc = new PdfDocument();
        doc.setPdfUa(PdfUaLevel.UA2).setMetadata(MetadataField.LANGUAGE, "en-GB")
                .setMetadata(MetadataField.TITLE, "PDF/UA from Java");
        return doc;
    }

    private static void assertCode(int code, Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), code);
        assertFalse(e.getMessage().isEmpty());
    }

    private static boolean has(byte[] pdf, String text) {
        return contains(pdf, text.getBytes(java.nio.charset.StandardCharsets.ISO_8859_1));
    }

    @Test
    public void rolesRaiseWithAbiCodeAndKeepTheBlockUnchanged() {
        try (PdfDocument doc = new PdfDocument()) {
            // No block yet.
            assertCode(Native.ERR_ARG, () -> doc.headingLast(1));
            assertCode(Native.ERR_ARG, () -> doc.altLast("a"));
            assertCode(Native.ERR_ARG, () -> doc.artifactLast());

            doc.addText("ABC");
            for (int bad : new int[] {-1, 0, 7, 256, Integer.MAX_VALUE, Integer.MIN_VALUE}) {
                assertCode(Native.ERR_ARG, () -> doc.headingLast(bad));
            }
            // Text takes no alternative text.
            assertCode(Native.ERR_ARG, () -> doc.altLast("text takes no alt"));
            assertSame(doc.headingLast(1), doc);
            // One role per block.
            assertCode(Native.ERR_ARG, () -> doc.headingLast(2));
            assertCode(Native.ERR_ARG, () -> doc.artifactLast());

            // An image is not text; the alternative text is checked.
            doc.addRawImage(2, 2, 3, PIXELS, 50f);
            assertCode(Native.ERR_ARG, () -> doc.headingLast(1));
            for (String bad : new String[] {"", "   ", "bell\u0007", "a".repeat(1025)}) {
                assertCode(Native.ERR_ARG, () -> doc.altLast(bad));
            }
            assertSame(doc.altLast("A grey gradient"), doc);
            assertCode(Native.ERR_ARG, () -> doc.altLast("again"));
            assertCode(Native.ERR_ARG, () -> doc.artifactLast());

            // A page break has no role.
            doc.addPageBreak();
            assertCode(Native.ERR_ARG, () -> doc.artifactLast());
            assertCode(Native.ERR_ARG, () -> doc.altLast("a"));
            assertCode(Native.ERR_ARG, () -> doc.headingLast(1));
        }
    }

    @Test
    public void nullNulAndClosedAreRejected() {
        try (PdfDocument doc = new PdfDocument()) {
            expectThrows(NullPointerException.class, () -> doc.setPdfUa(null));
            doc.addRawImage(2, 2, 3, PIXELS, 50f);
            expectThrows(NullPointerException.class, () -> doc.altLast(null));
            expectThrows(IllegalArgumentException.class, () -> doc.altLast("a\0b"));
            // The rejected calls left the image without a role.
            assertSame(doc.artifactLast(), doc);
        }
        PdfDocument closed = new PdfDocument();
        closed.close();
        expectThrows(IllegalStateException.class, () -> closed.setPdfUa(PdfUaLevel.UA2));
        expectThrows(IllegalStateException.class, () -> closed.headingLast(1));
        expectThrows(IllegalStateException.class, () -> closed.altLast("a"));
        expectThrows(IllegalStateException.class, () -> closed.artifactLast());
    }

    @Test
    public void rendersATaggedFileQpdfAccepts() {
        byte[] pdf;
        try (PdfDocument doc = ua()) {
            CustomFont font = doc.addFont(fontBytes());
            doc.addText("ABC DEA", font, 18f).headingLast(1);
            doc.addText("BCD ECA", font, 12f);
            doc.addText("ABC", font, 14f).headingLast(2);
            doc.addRawImage(2, 2, 3, PIXELS, 50f).altLast("A grey gradient");
            doc.addRawImage(2, 2, 3, PIXELS, 50f).artifactLast();
            doc.addText("DEA", font, 9f).artifactLast();
            doc.addText("ABC", font, 12f).linkLastToUri("https://example.com/ua");
            pdf = doc.render();
            assertEquals(doc.render(), pdf, "two renders are equal");
        }
        assertTrue(has(pdf, "/StructTreeRoot"));
        assertTrue(has(pdf, "/MarkInfo"));
        assertTrue(has(pdf, "pdfuaid:part"));
        assertTrue(has(pdf, "/Alt (A grey gradient)"));
        assertTrue(has(pdf, "/Lang (en-GB)"));
        checked("java_pdfua.pdf", pdf);
    }

    @Test
    public void rolesAreIgnoredWhenPdfUaIsOffAndTheLevelCanBeSetAgain() {
        try (PdfDocument doc = ua()) {
            CustomFont font = doc.addFont(fontBytes());
            doc.addText("ABC", font, 18f).headingLast(1);
            doc.addRawImage(2, 2, 3, PIXELS, 50f).altLast("A grey gradient");
            assertTrue(has(doc.render(), "/StructTreeRoot"));

            doc.setPdfUa(PdfUaLevel.OFF);
            byte[] plain = doc.render();
            assertFalse(has(plain, "/StructTreeRoot"));
            assertFalse(has(plain, "pdfuaid"));
            assertFalse(has(plain, "A grey gradient"));
            checked("java_pdfua_off.pdf", plain);

            // Roles are accepted with PDF/UA off.
            doc.addRawImage(2, 2, 3, PIXELS, 50f);
            doc.artifactLast();

            doc.setPdfUa(PdfUaLevel.UA2);
            assertTrue(has(doc.render(), "/StructTreeRoot"));
        }
    }

    @Test
    public void refusesADocumentThatCannotConformAndNamesTheBlock() {
        try (PdfDocument doc = ua()) {
            doc.addText("ABC", doc.addFont(fontBytes()), 12f).addText("built-in", Font.COURIER, 12f);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("block 1 (text)"), e.getMessage());
        }
        // An image with neither alternative text nor an artifact role.
        try (PdfDocument doc = ua()) {
            doc.addText("ABC", doc.addFont(fontBytes()), 12f).headingLast(1);
            doc.addRawImage(2, 2, 3, PIXELS, 50f);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("block 1 (image)"), e.getMessage());
            doc.altLast("A grey gradient");
            assertTrue(has(doc.render(), "/StructTreeRoot"));
        }
        // A missing title.
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPdfUa(PdfUaLevel.UA2).setMetadata(MetadataField.LANGUAGE, "en-GB");
            doc.addText("ABC", doc.addFont(fontBytes()), 12f);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().toLowerCase().contains("title"), e.getMessage());
        }
        // The first heading must be level 1.
        try (PdfDocument doc = ua()) {
            doc.addText("ABC", doc.addFont(fontBytes()), 12f).headingLast(2);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("block 0 (text)"), e.getMessage());
        }
    }
}
