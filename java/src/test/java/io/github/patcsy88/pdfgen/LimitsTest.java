package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.pageCount;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import org.testng.annotations.Test;

public class LimitsTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    @Test
    public void defaultsEqualTheCeilings() {
        try (PdfDocument doc = new PdfDocument()) {
            assertEquals(doc.getLimit(Limit.PAGES), 10000L);
            assertEquals(doc.getLimit(Limit.CONTENT_BYTES), 268435456L);
            assertEquals(doc.getLimit(Limit.COLUMNS), 256L);
            assertEquals(doc.getLimit(Limit.FONTS), 64L);
            assertEquals(doc.getLimit(Limit.FONT_FILE_BYTES), 16777216L);
        }
    }

    @Test
    public void setThenGetRoundTrips() {
        try (PdfDocument doc = new PdfDocument()) {
            assertSame(doc.setLimit(Limit.PAGES, 5), doc);
            doc.setLimit(Limit.CONTENT_BYTES, 1000).setLimit(Limit.COLUMNS, 3).setLimit(Limit.FONTS, 2)
                    .setLimit(Limit.FONT_FILE_BYTES, 4096);
            assertEquals(doc.getLimit(Limit.PAGES), 5L);
            assertEquals(doc.getLimit(Limit.CONTENT_BYTES), 1000L);
            assertEquals(doc.getLimit(Limit.COLUMNS), 3L);
            assertEquals(doc.getLimit(Limit.FONTS), 2L);
            assertEquals(doc.getLimit(Limit.FONT_FILE_BYTES), 4096L);
            // The limits belong to one document.
            try (PdfDocument other = new PdfDocument()) {
                assertEquals(other.getLimit(Limit.PAGES), 10000L);
            }
        }
    }

    private static void assertSame(Object actual, Object expected) {
        org.testng.Assert.assertSame(actual, expected);
    }

    @Test
    public void raisingAboveTheCeilingOrZeroPagesIsAnArgumentErrorAndKeepsTheOldValue() {
        try (PdfDocument doc = new PdfDocument()) {
            PdfException e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.PAGES, 10001));
            assertEquals(e.code(), Native.ERR_ARG);
            assertTrue(!e.getMessage().isEmpty());
            assertEquals(doc.getLimit(Limit.PAGES), 10000L);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.PAGES, 0));
            assertEquals(e.code(), Native.ERR_ARG);
            assertEquals(doc.getLimit(Limit.PAGES), 10000L);
            doc.setLimit(Limit.PAGES, 7);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.PAGES, 10001));
            assertEquals(e.code(), Native.ERR_ARG);
            assertEquals(doc.getLimit(Limit.PAGES), 7L);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.COLUMNS, 257));
            assertEquals(e.code(), Native.ERR_ARG);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.CONTENT_BYTES, 268435457L));
            assertEquals(e.code(), Native.ERR_ARG);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.FONTS, 65));
            assertEquals(e.code(), Native.ERR_ARG);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.FONT_FILE_BYTES, 16777217L));
            assertEquals(e.code(), Native.ERR_ARG);
            e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.FONT_FILE_BYTES, Long.MAX_VALUE));
            assertEquals(e.code(), Native.ERR_ARG);
        }
    }

    @Test
    public void negativeValuesAndNullLimitsAreRejectedBeforeTheNativeCall() {
        try (PdfDocument doc = new PdfDocument()) {
            expectThrows(IllegalArgumentException.class, () -> doc.setLimit(Limit.PAGES, -1));
            expectThrows(IllegalArgumentException.class, () -> doc.setLimit(Limit.PAGES, Long.MIN_VALUE));
            expectThrows(NullPointerException.class, () -> doc.setLimit(null, 1));
            expectThrows(NullPointerException.class, () -> doc.getLimit(null));
            assertEquals(doc.getLimit(Limit.PAGES), 10000L);
        }
    }

    @Test
    public void loweringPagesToOneFailsATwoPageRenderAndPassesAOnePageRender() {
        try (PdfDocument two = new PdfDocument(); PdfDocument one = new PdfDocument()) {
            two.setLimit(Limit.PAGES, 1);
            two.addText("page one").addPageBreak().addText("page two");
            PdfException e = expectThrows(PdfException.class, two::render);
            assertEquals(e.code(), Native.ERR_CORE);

            one.setLimit(Limit.PAGES, 1);
            one.addText("only page");
            assertEquals(pageCount(checked("limits_one_page.pdf", one.render())), 1);
        }
    }

    @Test
    public void fontsLimitOfZeroMakesAddFontFail() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setLimit(Limit.FONTS, 0);
            assertEquals(doc.getLimit(Limit.FONTS), 0L);
            PdfException e = expectThrows(PdfException.class, () -> doc.addFont(fontBytes()));
            assertEquals(e.code(), Native.ERR_CORE);
        }
    }

    @Test
    public void fontsAlreadyAddedMustFitTheNewLimit() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addFont(fontBytes());
            PdfException e = expectThrows(PdfException.class, () -> doc.setLimit(Limit.FONTS, 0));
            assertEquals(e.code(), Native.ERR_ARG);
            assertEquals(doc.getLimit(Limit.FONTS), 64L);
        }
    }

    @Test
    public void threeColumnTableFailsRenderUnderAColumnsCapOfTwo() {
        try (PdfDocument doc = new PdfDocument(); PdfTable table = new PdfTable(new float[] {100f, 100f, 100f})) {
            doc.setLimit(Limit.COLUMNS, 2);
            table.setHeader("a", "b", "c").addRow("1", "2", "3");
            doc.addTable(table);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
        }
    }

    @Test
    public void fontFileBytesCapRejectsAFontOneByteOverAndAcceptsItAtItsSize() {
        byte[] ttf = fontBytes();
        try (PdfDocument doc = new PdfDocument()) {
            doc.setLimit(Limit.FONT_FILE_BYTES, ttf.length - 1L);
            PdfException e = expectThrows(PdfException.class, () -> doc.addFont(ttf));
            assertEquals(e.code(), Native.ERR_CORE);
            doc.setLimit(Limit.FONT_FILE_BYTES, ttf.length);
            doc.addFont(ttf);
        }
    }

    @Test
    public void contentBytesCapFailsRenderAndCannotGoBelowHeldFontBytes() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setLimit(Limit.CONTENT_BYTES, 1);
            doc.addText("some page content");
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
        }
        byte[] ttf = fontBytes();
        try (PdfDocument doc = new PdfDocument()) {
            doc.addFont(ttf);
            PdfException e = expectThrows(PdfException.class,
                    () -> doc.setLimit(Limit.CONTENT_BYTES, ttf.length - 1L));
            assertEquals(e.code(), Native.ERR_ARG);
            assertEquals(doc.getLimit(Limit.CONTENT_BYTES), 268435456L);
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class, () -> doc.setLimit(Limit.PAGES, 1));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.getLimit(Limit.PAGES));
        assertTrue(e.getMessage().contains("closed"));
    }
}
