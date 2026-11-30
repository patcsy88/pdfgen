package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import org.testng.annotations.Test;

public class HeaderFooterTest {
    private static void assertRejected(Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), Native.ERR_ARG);
        assertFalse(e.getMessage().isEmpty());
    }

    @Test
    public void headerFooterStyleAndNumberingRender() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("first page").addPageBreak().addText("second page");
            assertSame(doc.setPageText(PageSlot.HEADER_LEFT, "Quarterly report"), doc);
            doc.setPageText(PageSlot.HEADER_RIGHT, "Draft {{x}}");
            doc.setPageText(PageSlot.FOOTER_CENTER, "Page {page} of {pages}");
            assertSame(doc.setPageBandStyle(PageBand.FOOTER, Font.COURIER_BOLD, 12), doc);
            doc.setPageBandStyle(PageBand.HEADER, Font.HELVETICA, 8.5f);
            assertSame(doc.setPageNumbering(5, true), doc);
            byte[] pdf = doc.render();
            checked("header-footer.pdf", pdf);
            String s = new String(pdf, java.nio.charset.StandardCharsets.ISO_8859_1);
            assertTrue(s.contains("Courier-Bold"));
        }
    }

    @Test
    public void clearingSlotsLeavesNoText() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("body");
            doc.setPageText(PageSlot.HEADER_CENTER, "UniqueHeaderMarker");
            doc.setPageText(PageSlot.HEADER_CENTER, null);
            doc.setPageText(PageSlot.FOOTER_LEFT, "UniqueFooterMarker");
            doc.setPageText(PageSlot.FOOTER_LEFT, "");
            byte[] pdf = doc.render();
            checked("header-footer-cleared.pdf", pdf);
            assertFalse(Support.contains(pdf, "UniqueHeaderMarker".getBytes()));
            assertFalse(Support.contains(pdf, "UniqueFooterMarker".getBytes()));
        }
    }

    @Test
    public void rejectedValuesRaiseWithAbiCode() {
        try (PdfDocument doc = new PdfDocument()) {
            assertRejected(() -> doc.setPageText(PageSlot.HEADER_LEFT, "{bad}"));
            assertRejected(() -> doc.setPageBandStyle(PageBand.HEADER, Font.HELVETICA, 0));
            assertRejected(() -> doc.setPageBandStyle(PageBand.FOOTER, Font.HELVETICA, 21));
            assertRejected(() -> doc.setPageBandStyle(PageBand.FOOTER, Font.HELVETICA, Float.NaN));
            assertRejected(() -> doc.setPageNumbering(1_000_001, false));
        }
    }

    @Test
    public void argumentChecksHappenBeforeTheNativeCall() {
        try (PdfDocument doc = new PdfDocument()) {
            expectThrows(NullPointerException.class, () -> doc.setPageText(null, "x"));
            expectThrows(NullPointerException.class, () -> doc.setPageBandStyle(null, Font.HELVETICA, 9));
            expectThrows(NullPointerException.class, () -> doc.setPageBandStyle(PageBand.HEADER, (Font) null, 9));
            expectThrows(IllegalArgumentException.class, () -> doc.setPageText(PageSlot.HEADER_LEFT, "a\0b"));
            expectThrows(IllegalArgumentException.class, () -> doc.setPageNumbering(-1, false));
            expectThrows(IllegalArgumentException.class, () -> doc.setPageNumbering(1L << 32, false));
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class,
                () -> doc.setPageText(PageSlot.HEADER_LEFT, "x"));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.setPageBandStyle(PageBand.HEADER, Font.HELVETICA, 9));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.setPageNumbering(1, false));
        assertTrue(e.getMessage().contains("closed"));
    }
}
