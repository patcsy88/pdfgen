package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.pageCount;
import static io.github.patcsy88.pdfgen.Support.qpdf;
import static io.github.patcsy88.pdfgen.Support.qdf;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertNotEquals;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import org.testng.annotations.Test;

/** Custom-font PDFs go to the OS temp dir, not test-output/: the Arlington check cannot validate Type0 fonts yet. */
public class CustomFontTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    /** Renders, requires {@code qpdf --check} to pass on a temp copy, deletes it, returns the decompressed text. */
    private static String checkedTemp(byte[] pdf) throws IOException {
        Path path = Files.createTempFile("pdfgen-font-", ".pdf");
        try {
            Files.write(path, pdf);
            Support.Result r = qpdf("--check", path.toString());
            assertEquals(r.status(), 0, "qpdf --check exited " + r.status() + ":\n" + r.output());
            assertEquals(pageCount(path), 1);
            return qdf(path);
        } finally {
            Files.deleteIfExists(path);
        }
    }

    @Test
    public void rendersTextInACustomFontAsType0() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            CustomFont f = doc.addFont(fontBytes());
            doc.addText("AB C W i \u00c4 \u0416 \u4e2d \ud83d\ude00", f, 14f);
            pdf = doc.render();
        }
        assertEquals(new String(pdf, 0, 8, StandardCharsets.ISO_8859_1), "%PDF-2.0");
        assertTrue(checkedTemp(pdf).contains("/Type0"));
    }

    @Test
    public void twoFontsGetDistinctUsableHandlesAlongsideBuiltIns() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            CustomFont a = doc.addFont(fontBytes());
            CustomFont b = doc.addFont(fontBytes());
            assertNotEquals(a.code(), b.code());
            assertTrue(a.code() >= 12 && b.code() >= 12);
            doc.addText("ABC", a, 12f).addText("DE", b, 12f).addText("built-in still works");
            pdf = doc.render();
        }
        String text = checkedTemp(pdf);
        assertTrue(text.contains("/Type0"));
        assertTrue(text.contains("/BaseFont /Helvetica"));
    }

    @Test
    public void rejectsAHandleFromAnotherDocumentButWorksAfterOthersExist() throws IOException {
        try (PdfDocument one = new PdfDocument(); PdfDocument two = new PdfDocument()) {
            CustomFont f1 = one.addFont(fontBytes());
            CustomFont f2 = two.addFont(fontBytes());
            expectThrows(IllegalArgumentException.class, () -> two.addText("A", f1, 12f));
            expectThrows(IllegalArgumentException.class, () -> one.addText("A", f2, 12f));
            one.addText("ABC", f1, 12f);
            two.addText("ABC", f2, 12f);
            assertTrue(checkedTemp(one.render()).contains("/Type0"));
            assertTrue(checkedTemp(two.render()).contains("/Type0"));
        }
    }

    @Test
    public void badFontBytesGiveTheLibraryError() {
        try (PdfDocument doc = new PdfDocument()) {
            for (byte[] bad : new byte[][] {{1, 2, 3, 4, 5, 6, 7, 8}, {}}) {
                PdfException e = expectThrows(PdfException.class, () -> doc.addFont(bad));
                assertEquals(e.code(), -4);
                assertTrue(e.getMessage().contains("bad font"), e.getMessage());
            }
            expectThrows(NullPointerException.class, () -> doc.addFont(null));
            expectThrows(NullPointerException.class, () -> doc.addText("x", (CustomFont) null, 12f));
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        CustomFont f = doc.addFont(fontBytes());
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class, () -> doc.addText("A", f, 12f));
        assertTrue(e.getMessage().contains("closed"));
        expectThrows(IllegalStateException.class, () -> doc.addFont(fontBytes()));
    }
}
