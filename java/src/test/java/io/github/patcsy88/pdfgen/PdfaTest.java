package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.qpdf;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import org.testng.annotations.Test;

/**
 * PDF/A-4. The files go to java/pdfa-output/, which CI validates with veraPDF. They stay out of test-output/: the
 * Arlington check run over it has no model for an output intent or a CID font.
 */
public class PdfaTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();
    private static final Path PDFA_OUT = Path.of("pdfa-output").toAbsolutePath();

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    private static PdfDocument pdfa() {
        PdfDocument doc = new PdfDocument();
        doc.setPdfa(PdfaLevel.A4).setMetadata(MetadataField.LANGUAGE, "en-GB")
                .setMetadata(MetadataField.TITLE, "PDF/A from Java")
                .setMetadata(MetadataField.CREATED, "2026-11-29T14:45:26+08:00");
        return doc;
    }

    private static String latin1(byte[] b) {
        return new String(b, StandardCharsets.ISO_8859_1);
    }

    @Test
    public void rendersAPdfaFileWithXmpAnOutputIntentAndNoBuiltInFonts() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = pdfa()) {
            CustomFont font = doc.addFont(fontBytes());
            doc.addText("ABC DEA BCD", font, 14f);
            try (PdfTable table = new PdfTable(new float[] {100f, 100f}, 10f)) {
                table.setHeader("AB", "CD").addRow("A", "B");
                assertEquals(doc.addTable(table, font), doc);
            }
            doc.addSvg("<svg viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\" fill-opacity=\"0.5\"/></svg>", 50f);
            doc.setPageText(PageSlot.FOOTER_CENTER, "ABC").setPageBandStyle(PageBand.FOOTER, font, 9f);
            pdf = doc.render();
            assertEquals(doc.render(), pdf, "two renders are equal");
        }
        String text = latin1(pdf);
        assertTrue(text.contains("<pdfaid:part>4</pdfaid:part>"));
        assertTrue(text.contains("<pdfaid:rev>2020</pdfaid:rev>"));
        assertTrue(text.contains("/OutputIntents"));
        assertTrue(text.contains("/Lang (en-GB)"));
        assertFalse(text.contains("/BaseFont /Helvetica"));
        assertFalse(text.contains("/CreationDate"));
        Files.createDirectories(PDFA_OUT);
        Path path = PDFA_OUT.resolve("java_pdfa.pdf");
        Files.write(path, pdf);
        Support.Result r = qpdf("--check", path.toString());
        assertEquals(r.status(), 0, "qpdf --check exited " + r.status() + ":\n" + r.output());
    }

    @Test
    public void refusesABuiltInFaceAndNamesTheBlock() {
        try (PdfDocument doc = pdfa()) {
            CustomFont font = doc.addFont(fontBytes());
            doc.addText("ABC", font, 12f).addText("built-in", Font.COURIER, 12f);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), -4);
            assertTrue(e.getMessage().contains("block 1 (text)"), e.getMessage());
        }
        try (PdfDocument doc = pdfa(); PdfTable table = new PdfTable(new float[] {100f}, 10f)) {
            table.addRow("A");
            doc.addTable(table);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertTrue(e.getMessage().contains("block 0 (table)"), e.getMessage());
        }
        // A character the font lacks is refused too: PDF/A forbids .notdef.
        try (PdfDocument doc = pdfa()) {
            doc.addText("ABC z", doc.addFont(fontBytes()), 12f);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertTrue(e.getMessage().contains("block 0 (text)") && e.getMessage().contains("U+007A"), e.getMessage());
        }
    }

    @Test
    public void offTurnsPdfaBackOffAndNullIsRejected() {
        try (PdfDocument doc = pdfa()) {
            doc.addText("ABC", doc.addFont(fontBytes()), 12f);
            assertTrue(latin1(doc.render()).contains("pdfaid"));
            doc.setPdfa(PdfaLevel.OFF);
            String plain = latin1(doc.render());
            assertFalse(plain.contains("pdfaid"));
            assertFalse(plain.contains("/OutputIntents"));
            expectThrows(NullPointerException.class, () -> doc.setPdfa(null));
        }
        PdfDocument closed = new PdfDocument();
        closed.close();
        expectThrows(IllegalStateException.class, () -> closed.setPdfa(PdfaLevel.A4));
    }

    @Test
    public void tableInACustomFontChecksItsArguments() throws IOException {
        try (PdfDocument one = new PdfDocument(); PdfDocument two = new PdfDocument();
                PdfTable table = new PdfTable(new float[] {100f}, 10f)) {
            CustomFont font = one.addFont(fontBytes());
            table.setHeader("AB").addRow("A");
            expectThrows(NullPointerException.class, () -> one.addTable(null, font));
            expectThrows(NullPointerException.class, () -> one.addTable(table, null));
            expectThrows(IllegalArgumentException.class, () -> two.addTable(table, font));
            one.addTable(table, font);
            byte[] pdf = one.render();
            assertTrue(latin1(pdf).contains("/Type0"));
            Path path = Files.createTempFile("pdfgen-font-table-", ".pdf");
            try {
                Files.write(path, pdf);
                Support.Result r = qpdf("--check", path.toString());
                assertEquals(r.status(), 0, r.output());
            } finally {
                Files.deleteIfExists(path);
            }
        }
    }
}
