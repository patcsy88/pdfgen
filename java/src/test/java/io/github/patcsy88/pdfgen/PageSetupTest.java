package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.qdf;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.util.regex.Pattern;
import org.testng.annotations.Test;

public class PageSetupTest {
    private static final Pattern MEDIA_BOX_LETTER = Pattern.compile("/MediaBox \\[\\s*0\\s+0\\s+612\\s+792\\s*\\]");

    private static void assertRejected(Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), Native.ERR_ARG);
        assertTrue(e.getMessage().contains("bad dimension"), e.getMessage());
    }

    @Test
    public void letterPageWithMarginsSetsMediaBoxAndTextOrigin() {
        try (PdfDocument doc = new PdfDocument()) {
            assertSame(doc.setPage(612, 792, 36, 50, 50, 72), doc);
            doc.addText("body", Font.HELVETICA, 12);
            String text = qdf(checked("page-setup-letter.pdf", doc.render()));
            // qpdf --qdf lays the array out over several lines.
            assertTrue(MEDIA_BOX_LETTER.matcher(text).find());
            assertTrue(text.contains("72.00 744.00 Td"));
        }
    }

    @Test
    public void eachMarginPlacesAndSizesContentOnItsOwnSide() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPage(612, 792, 36, 40, 60, 72).addRawImage(1, 1, 1, new byte[] {0}, 10000);
            String text = qdf(checked("page-setup-margins.pdf", doc.render()));
            // Width clamps to the text width 612 - 40 - 72 = 500; y = 792 - 36 - 500.
            assertTrue(text.contains("500.00 0 0 500.00 72.00 256.00 cm"));
        }
    }

    @Test
    public void rejectedValuesKeepThePreviousPage() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPage(612, 792, 36, 50, 50, 72).addText("body", Font.HELVETICA, 12);
            byte[] before = doc.render();
            assertRejected(() -> doc.setPage(71, 792, 36, 50, 50, 72));
            assertRejected(() -> doc.setPage(612, 14401, 36, 50, 50, 72));
            assertRejected(() -> doc.setPage(Float.NaN, 792, 36, 50, 50, 72));
            assertRejected(() -> doc.setPage(612, 792, -1, 50, 50, 72));
            assertRejected(() -> doc.setPage(612, 792, 36, 50, 50, Float.NaN));
            assertRejected(() -> doc.setPage(612, 792, 36, 300, 50, 300));
            assertRejected(() -> doc.setPage(612, 792, 400, 50, 400, 72));
            assertEquals(doc.render(), before);
        }
    }

    @Test
    public void explicitDefaultsRenderLikeNeverSettingThePage() {
        byte[] untouched;
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("body", Font.HELVETICA, 12);
            untouched = doc.render();
        }
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPage(595, 842, 50, 50, 50, 50).addText("body", Font.HELVETICA, 12);
            assertEquals(doc.render(), untouched);
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class,
                () -> doc.setPage(612, 792, 36, 50, 50, 72));
        assertTrue(e.getMessage().contains("closed"));
    }
}
