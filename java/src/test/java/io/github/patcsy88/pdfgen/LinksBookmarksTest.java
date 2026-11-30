package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.contains;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.util.Arrays;
import org.testng.annotations.Test;

public class LinksBookmarksTest {
    private static void assertCode(int code, Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), code);
        assertFalse(e.getMessage().isEmpty());
    }

    @Test
    public void linksAnchorsAndBookmarksRender() {
        try (PdfDocument doc = new PdfDocument()) {
            assertSame(doc.addBookmark("UniqueBookmarkTitle", 1), doc);
            assertSame(doc.addAnchor("top"), doc);
            assertSame(doc.addText("Visit the site"), doc);
            assertSame(doc.linkLastToUri("https://example.com/unique-target"), doc);
            doc.addPageBreak().addText("Back to the top");
            assertSame(doc.linkLastToAnchor("top"), doc);
            byte[] pdf = doc.render();
            checked("links-bookmarks.pdf", pdf);
            assertTrue(contains(pdf, "/Subtype /Link".getBytes()));
            assertTrue(contains(pdf, "https://example.com/unique-target".getBytes()));
            assertTrue(contains(pdf, "/Title (UniqueBookmarkTitle".getBytes()));
            assertTrue(contains(pdf, "/Outlines".getBytes()));
        }
    }

    @Test
    public void rejectedCallsRaiseWithAbiCode() {
        try (PdfDocument doc = new PdfDocument()) {
            assertCode(Native.ERR_ARG, () -> doc.linkLastToUri("https://example.com"));
            assertCode(Native.ERR_ARG, () -> doc.linkLastToAnchor("a"));
            assertCode(Native.ERR_ARG, () -> doc.addBookmark("t", 0));
            assertCode(Native.ERR_ARG, () -> doc.addBookmark("t", 9));
            doc.addText("block");
            assertCode(Native.ERR_ARG, () -> doc.linkLastToUri("javascript:alert(1)"));
            doc.linkLastToUri("https://example.com");
            assertCode(Native.ERR_ARG, () -> doc.linkLastToUri("https://example.org"));
        }
    }

    @Test
    public void problemsFoundAtRenderRaiseCoreError() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x").linkLastToAnchor("missing");
            assertCode(Native.ERR_CORE, doc::render);
        }
        try (PdfDocument doc = new PdfDocument()) {
            doc.addBookmark("deep", 2).addText("x");
            assertCode(Native.ERR_CORE, doc::render);
        }
    }

    @Test
    public void nullAndNulArgumentsAreRejectedBeforeTheNativeCall() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x");
            expectThrows(NullPointerException.class, () -> doc.addAnchor(null));
            expectThrows(NullPointerException.class, () -> doc.addBookmark(null, 1));
            expectThrows(NullPointerException.class, () -> doc.linkLastToUri(null));
            expectThrows(NullPointerException.class, () -> doc.linkLastToAnchor(null));
            expectThrows(IllegalArgumentException.class, () -> doc.addAnchor("a\0b"));
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        expectThrows(IllegalStateException.class, () -> doc.addAnchor("a"));
        expectThrows(IllegalStateException.class, () -> doc.addBookmark("t", 1));
        expectThrows(IllegalStateException.class, () -> doc.linkLastToUri("https://example.com"));
        expectThrows(IllegalStateException.class, () -> doc.linkLastToAnchor("a"));
    }

    @Test
    public void rejectedCallsLeaveTheRenderedDocumentUnchanged() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("plain").addPageBreak().addText("text");
            byte[] before = doc.render();
            assertCode(Native.ERR_ARG, () -> doc.linkLastToUri("javascript:alert(1)"));
            assertCode(Native.ERR_ARG, () -> doc.addBookmark("t", 0));
            assertCode(Native.ERR_ARG, () -> doc.addBookmark("t", 9));
            byte[] after = doc.render();
            assertTrue(Arrays.equals(before, after));
            assertFalse(contains(after, "/Outlines".getBytes()));
            assertFalse(contains(after, "/Annots".getBytes()));
            assertFalse(contains(after, "/Subtype /Link".getBytes()));
        }
    }
}
