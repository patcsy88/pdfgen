package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.pageCount;
import static io.github.patcsy88.pdfgen.Support.qdf;
import static io.github.patcsy88.pdfgen.Support.qpdf;
import static io.github.patcsy88.pdfgen.Support.render;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import org.testng.annotations.Test;

public class HtmlTest {
    private static final String PAGE = "<h1>Report</h1>\n<p>Hello world</p>\n"
            + "<p><a href=\"https://example.com/x\">Read more</a></p>";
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
    public void aPageRendersAndItsTextAndLinkReadBack() {
        try (PdfDocument doc = new PdfDocument()) {
            assertSame(doc.addHtml(PAGE), doc);
            Path path = checked("html.pdf", doc.render());
            assertEquals(pageCount(path), 1);
            String text = qdf(path);
            for (String shown : new String[] {"(Report) Tj", "(Hello world) Tj", "(Read more) Tj",
                    "/URI (https://example.com/x)"}) {
                assertTrue(text.contains(shown), shown);
            }
            assertFalse(text.contains("/Outlines"));

            doc.addHtml("<p>Second</p>");
            String both = qdf(checked("html_two.pdf", doc.render()));
            assertTrue(both.indexOf("(Report) Tj") < both.indexOf("(Second) Tj"));
        }
    }

    @Test
    public void theBookmarksFlagAddsAnOutlineForTheHeadings() {
        String text = qdf(checked("html_bookmarks.pdf", render(d -> d.addHtml(PAGE, true))));
        assertTrue(text.contains("/Outlines") && text.contains("/Title (Report)"), text);
        byte[] plain = render(d -> d.addHtml(PAGE));
        assertTrue(Arrays.equals(render(d -> d.addHtml(PAGE, false)), plain));
    }

    @Test
    public void anErrorNamesTheLineAndTheFeatureAndChangesNothing() {
        String[][] cases = {
            {"<html lang=\"fr\"><head><title>New</title></head><body>\n<h1>T</h1>\n<p style=\"float: left\">x</p></body></html>",
                "line 3", "float"},
            {"<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>", "line 3", "script"},
            {"<h1>T</h1>\n<p>x <b>y</b> z</p>", "line 2", "split"},
            {"<p>ok</p>\n<p>unclosed", "line 2", "p"},
        };
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("Existing").addHtml("<p>kept</p>");
            byte[] before = doc.render();
            for (String[] c : cases) {
                PdfException e = expectThrows(PdfException.class, () -> doc.addHtml(c[0], true));
                assertEquals(e.code(), -4, c[0]);
                for (String part : new String[] {"bad html", c[1], c[2]}) {
                    assertTrue(e.getMessage().contains(part), part + " in " + e.getMessage());
                }
                assertTrue(Arrays.equals(doc.render(), before), c[0]);
            }
            PdfException big = expectThrows(PdfException.class, () -> doc.addHtml(" ".repeat(16 * 1024 * 1024 + 1)));
            assertEquals(big.code(), -4);
            assertTrue(big.getMessage().contains("limit"), big.getMessage());
            assertTrue(Arrays.equals(doc.render(), before), "a rejected page leaves the document unchanged");
        }
    }

    @Test
    public void badArgumentsThrow() {
        PdfDocument doc = new PdfDocument();
        expectThrows(NullPointerException.class, () -> doc.addHtml(null));
        expectThrows(NullPointerException.class, () -> doc.addHtml(null, true));
        expectThrows(IllegalArgumentException.class, () -> doc.addHtml("<p>\ud800</p>"));
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class, () -> doc.addHtml(PAGE));
        assertTrue(e.getMessage().contains("closed"));
    }

    @Test
    public void nameFontLetsFontFamilyUseAnAddedFontAndRefusesADuplicate() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            CustomFont regular = doc.addFont(fontBytes());
            CustomFont bold = doc.addFont(fontBytes());
            assertSame(doc.nameFont("Test", regular), doc);
            for (String name : new String[] {"test", "a,b", ""}) {
                PdfException e = expectThrows(PdfException.class, () -> doc.nameFont(name, bold));
                assertEquals(e.code(), -3, name);
                assertTrue(e.getMessage().contains("bad font"), e.getMessage());
            }
            doc.nameFont("Test Bold", bold);

            doc.addHtml("<p style=\"font-family: Test\">ABC</p>\n<p style=\"font-family: Test Bold\">ABC</p>");
            pdf = doc.render();
            PdfException unknown = expectThrows(PdfException.class,
                    () -> doc.addHtml("<p>ok</p>\n<p style=\"font-family: Nowhere\">x</p>"));
            assertEquals(unknown.code(), -4);
            assertTrue(unknown.getMessage().contains("line 2") && unknown.getMessage().contains("Nowhere"),
                    unknown.getMessage());
            assertTrue(Arrays.equals(doc.render(), pdf));
        }
        // Custom-font PDFs stay out of test-output/: the Arlington check cannot validate Type0 fonts yet.
        Path temp = Files.createTempFile("pdfgen-html-font-", ".pdf");
        try {
            Files.write(temp, pdf);
            Support.Result r = qpdf("--check", temp.toString());
            assertEquals(r.status(), 0, r.output());
            assertTrue(qdf(temp).contains("/Type0"));
        } finally {
            Files.deleteIfExists(temp);
        }
    }

    @Test
    public void nameFontChecksItsArguments() {
        PdfDocument one = new PdfDocument();
        try (PdfDocument two = new PdfDocument()) {
            CustomFont font = one.addFont(fontBytes());
            expectThrows(IllegalArgumentException.class, () -> two.nameFont("Test", font));
            expectThrows(NullPointerException.class, () -> one.nameFont(null, font));
            expectThrows(NullPointerException.class, () -> one.nameFont("Test", null));
            expectThrows(IllegalArgumentException.class, () -> one.nameFont("Te\0st", font));
            one.close();
            IllegalStateException e = expectThrows(IllegalStateException.class, () -> one.nameFont("Test", font));
            assertTrue(e.getMessage().contains("closed"));
        }
    }
}
