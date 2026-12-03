package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.pageCount;
import static io.github.patcsy88.pdfgen.Support.qdf;
import static io.github.patcsy88.pdfgen.Support.render;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.Arrays;
import org.testng.annotations.Test;

public class SvgTest {
    private static final String SVG = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 50\">"
            + "<rect x=\"10\" y=\"5\" width=\"30\" height=\"20\" fill=\"#f00\" fill-opacity=\"0.5\"/>"
            + "<path d=\"M0 0 L100 50\" stroke=\"blue\"/><text x=\"5\" y=\"45\" font-size=\"8\">Hi</text></svg>";

    @Test
    public void drawsAnSvgAsVectorOperatorsNotAnImage() {
        Path path = checked("svg.pdf", render(d -> d.addSvg(SVG, 200)));
        String text = qdf(path);
        // A 100 x 50 viewBox at 200 pt is 200 x 100 pt, clipped at the top margin (y 792 - 100).
        assertTrue(text.contains("50 692 200 100 re W n"), text);
        assertTrue(text.contains("2 0 0 -2 50 792 cm"));
        assertTrue(text.contains("1 0 0 rg"));
        assertTrue(text.contains("0 0 1 RG"));
        assertTrue(text.contains("0 0 m\n100 50 l\nB")); // an open path is filled (black by default) as well as stroked
        assertTrue(text.contains("(Hi) Tj"));
        assertTrue(text.contains("/Type /ExtGState"));
        assertFalse(text.contains("/Subtype /Image"));
        assertEquals(pageCount(path), 1);
    }

    @Test
    public void aStringAndBytesGiveTheSameDocumentAndAreDeterministic() {
        byte[] fromString = render(d -> d.addSvg(SVG, 120));
        assertTrue(Arrays.equals(fromString, render(d -> d.addSvg(SVG.getBytes(StandardCharsets.UTF_8), 120))));
        assertTrue(Arrays.equals(fromString, render(d -> d.addSvg(SVG, 120))));
        checked("svg_alike.pdf", fromString);
    }

    @Test
    public void aStringIsSentAsUtf8() {
        String svg = "<svg viewBox=\"0 0 100 20\"><text x=\"1\" y=\"15\" font-size=\"10\">caf\u00e9 \u4e2d</text></svg>";
        String text = qdf(checked("svg_utf8.pdf", render(d -> d.addSvg(svg, 100))));
        // The WinAnsi byte E9 (qdf is read as ISO-8859-1) and `?` for a character outside WinAnsi.
        assertTrue(text.contains("(caf\u00e9 ?) Tj"));
    }

    @Test
    public void aRejectedSvgThrowsWithTheLineAndFeatureAndChangesNothing() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("kept", Font.HELVETICA, 12);
            byte[] before = doc.render();
            PdfException gradient = expectThrows(PdfException.class,
                    () -> doc.addSvg("<svg viewBox=\"0 0 10 10\">\n<linearGradient id=\"g\"/></svg>", 100));
            assertEquals(gradient.code(), -4);
            assertTrue(gradient.getMessage().contains("line 2") && gradient.getMessage().contains("linearGradient"),
                    gradient.getMessage());
            PdfException paint = expectThrows(PdfException.class, () -> doc
                    .addSvg("<svg viewBox=\"0 0 10 10\"><rect width=\"1\" height=\"1\" fill=\"url(#g)\"/></svg>", 100));
            assertTrue(paint.getMessage().contains("paint server"), paint.getMessage());
            PdfException doctype = expectThrows(PdfException.class,
                    () -> doc.addSvg("<!DOCTYPE svg [<!ENTITY x \"y\">]><svg viewBox=\"0 0 1 1\"/>", 100));
            assertTrue(doctype.getMessage().contains("DOCTYPE"), doctype.getMessage());
            PdfException utf8 = expectThrows(PdfException.class, () -> doc.addSvg(new byte[] {0x3c, 0x73, (byte) 0xff}, 100));
            assertTrue(utf8.getMessage().contains("UTF-8"), utf8.getMessage());
            PdfException huge = expectThrows(PdfException.class, () -> doc.addSvg(new byte[(8 << 20) + 1], 100));
            assertEquals(huge.code(), -4);
            assertTrue(huge.getMessage().contains("bytes"), huge.getMessage());
            assertTrue(Arrays.equals(doc.render(), before), "a rejected SVG leaves the document unchanged");
        }
    }

    @Test
    public void aBadWidthAndBadArgumentsThrow() {
        try (PdfDocument doc = new PdfDocument()) {
            for (float w : new float[] {0f, -1f, Float.NaN, Float.POSITIVE_INFINITY}) {
                PdfException e = expectThrows(PdfException.class, () -> doc.addSvg(SVG, w));
                assertEquals(e.code(), -3, "width " + w);
                assertTrue(e.getMessage().contains("svg width"), e.getMessage());
            }
            expectThrows(NullPointerException.class, () -> doc.addSvg((String) null, 100));
            expectThrows(NullPointerException.class, () -> doc.addSvg((byte[]) null, 100));
            expectThrows(IllegalArgumentException.class, () -> doc.addSvg("<svg viewBox=\"0 0 1 1\">\ud800</svg>", 100));
        }
    }

    @Test
    public void anSvgBlockCanBeALinkAnAnchorAndABookmarkTarget() {
        byte[] pdf = render(d -> {
            d.addBookmark("Figure", 1).addAnchor("fig").addSvg(SVG, 100).linkLastToUri("https://example.com/f");
            d.addText("see the figure").linkLastToAnchor("fig");
        });
        String text = qdf(checked("svg_links.pdf", pdf));
        assertEquals(text.split("/Subtype /Link", -1).length - 1, 2);
        assertTrue(text.contains("/URI (https://example.com/f)"));
        assertTrue(text.contains("/Outlines"));
    }

    @Test
    public void blocksStackAndFlowToNewPagesLikeImages() {
        // 300 pt high and 8 pt apart: two to a page.
        byte[] pdf = render(d -> {
            for (int i = 0; i < 5; i++) {
                d.addSvg("<svg viewBox=\"0 0 400 300\"/>", 400);
            }
        });
        assertEquals(pageCount(checked("svg_flow.pdf", pdf)), 3);
    }

    @Test
    public void aClosedDocumentThrows() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        expectThrows(IllegalStateException.class, () -> doc.addSvg(SVG, 100));
        expectThrows(IllegalStateException.class, () -> doc.addSvg(SVG.getBytes(StandardCharsets.UTF_8), 100));
    }
}
