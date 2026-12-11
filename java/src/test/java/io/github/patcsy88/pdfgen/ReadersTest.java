package io.github.patcsy88.pdfgen;

import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertNotEquals;
import static org.testng.Assert.assertNull;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import java.util.EnumSet;
import java.util.List;
import org.testng.annotations.Test;

/** The readers of what a document holds, and the text measure, through the real native library. */
public class ReadersTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();
    private static final ZoneOffset UTC = ZoneOffset.UTC;
    private static final ZoneOffset PLUS_8 = ZoneOffset.ofHours(8);
    /** A result is an f32: 2278 * 12 / 1000 is 27.336 to about 1e-6, far inside this. */
    private static final float TOLERANCE = 0.001f;
    private static final String EMOJI = "\ud83d\ude00";

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    private static void assertWidth(float actual, float expected) {
        assertEquals(actual, expected, TOLERANCE);
    }

    private static PdfException code(int code, Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), code);
        assertFalse(e.getMessage().isEmpty());
        return e;
    }

    @Test
    public void aNewDocumentReadsItsDefaults() {
        try (PdfDocument doc = new PdfDocument()) {
            assertEquals(doc.getPage(), new PageSetup(595f, 842f, 50f, 50f, 50f, 50f));
            for (MetadataField field : MetadataField.values()) {
                assertNull(doc.getMetadata(field), field.name());
            }
            assertNull(doc.getCreated());
            assertNull(doc.getModified());
            for (PageSlot slot : PageSlot.values()) {
                assertNull(doc.getPageText(slot), slot.name());
            }
            for (PageBand band : PageBand.values()) {
                assertEquals(doc.getPageBandStyle(band), new BandStyle(Font.HELVETICA, 9f), band.name());
            }
            assertEquals(doc.getPageNumbering(), new PageNumbering(1, false));
            assertSame(doc.getPdfa(), PdfaLevel.OFF);
            assertSame(doc.getPdfUa(), PdfUaLevel.OFF);
            EncryptionInfo encryption = doc.getEncryption();
            assertFalse(encryption.enabled());
            assertTrue(encryption.permissions().isEmpty());
        }
    }

    @Test
    public void pageSizeMarginsAndNumberingReadWhatWasSet() {
        try (PdfDocument doc = new PdfDocument()) {
            // Six different values, so a swapped margin shows.
            PageSetup page = new PageSetup(300.5f, 400.25f, 10f, 20f, 30f, 40f);
            doc.setPage(page.width(), page.height(), page.marginTop(), page.marginRight(), page.marginBottom(),
                    page.marginLeft());
            assertEquals(doc.getPage(), page);
            // A refused page leaves the old one readable.
            code(Native.ERR_ARG, () -> doc.setPage(1f, 400f, 10f, 10f, 10f, 10f));
            assertEquals(doc.getPage(), page);

            doc.setPageNumbering(7, true);
            assertEquals(doc.getPageNumbering(), new PageNumbering(7, true));
            doc.setPageNumbering(1_000_000, false);
            assertEquals(doc.getPageNumbering(), new PageNumbering(1_000_000, false));
            doc.setPageNumbering(0, true);
            assertEquals(doc.getPageNumbering(), new PageNumbering(0, true));
            code(Native.ERR_ARG, () -> doc.setPageNumbering(1_000_001, false));
            assertEquals(doc.getPageNumbering(), new PageNumbering(0, true));
        }
    }

    @Test
    public void textMetadataRoundTripsInItsOwnFieldAndUnsetIsNullNotEmpty() {
        String title = "T" + EMOJI + " caf\u00e9 \u4e2d\u6587\nsecond line\ttabbed";
        try (PdfDocument doc = new PdfDocument()) {
            doc.setMetadata(MetadataField.TITLE, title);
            assertEquals(doc.getMetadata(MetadataField.TITLE), title);
            assertNull(doc.getMetadata(MetadataField.AUTHOR));

            // A different value in every field: an id mix-up in the reader would show.
            MetadataField[] text = {MetadataField.TITLE, MetadataField.AUTHOR, MetadataField.SUBJECT,
                MetadataField.KEYWORDS, MetadataField.CREATOR, MetadataField.PRODUCER};
            for (MetadataField field : text) {
                doc.setMetadata(field, field.name().toLowerCase() + " " + EMOJI);
            }
            doc.setMetadata(MetadataField.LANGUAGE, "en-GB");
            for (MetadataField field : text) {
                assertEquals(doc.getMetadata(field), field.name().toLowerCase() + " " + EMOJI, field.name());
            }
            assertEquals(doc.getMetadata(MetadataField.LANGUAGE), "en-GB");
            assertNull(doc.getMetadata(MetadataField.CREATED));

            // Clearing with null and with "" both read back as unset, and only that field.
            doc.setMetadata(MetadataField.AUTHOR, null);
            doc.setMetadata(MetadataField.SUBJECT, "");
            assertNull(doc.getMetadata(MetadataField.AUTHOR));
            assertNull(doc.getMetadata(MetadataField.SUBJECT));
            assertEquals(doc.getMetadata(MetadataField.KEYWORDS), "keywords " + EMOJI);

            // The longest value comes back whole: the length the library returns counts the NUL.
            String longest = "x".repeat(65536);
            doc.setMetadata(MetadataField.KEYWORDS, longest);
            assertEquals(doc.getMetadata(MetadataField.KEYWORDS), longest);
        }
    }

    @Test
    public void datesKeepTheirOffsetAndUnsetIsNull() {
        try (PdfDocument doc = new PdfDocument()) {
            OffsetDateTime created = OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, PLUS_8);
            doc.setCreated(created);
            OffsetDateTime read = doc.getCreated();
            assertEquals(read, created);
            assertEquals(read.getOffset(), PLUS_8, "the offset is kept, not converted to UTC");
            assertEquals(doc.getMetadata(MetadataField.CREATED), "2026-11-29T14:45:26+08:00");
            assertNull(doc.getModified());

            OffsetDateTime west = OffsetDateTime.of(2026, 1, 2, 3, 4, 5, 0, ZoneOffset.ofHoursMinutes(-5, -30));
            doc.setModified(west);
            assertEquals(doc.getModified(), west);
            assertEquals(doc.getModified().getOffset(), ZoneOffset.ofHoursMinutes(-5, -30));
            assertEquals(doc.getCreated(), created, "the two dates are separate fields");

            // A zero offset reads as Z whichever way it was written.
            doc.setMetadata(MetadataField.MODIFIED, "2026-11-30T01:02:03+00:00");
            assertEquals(doc.getMetadata(MetadataField.MODIFIED), "2026-11-30T01:02:03Z");
            assertEquals(doc.getModified(), OffsetDateTime.of(2026, 11, 30, 1, 2, 3, 0, UTC));
            assertEquals(doc.getModified().getOffset(), UTC);

            // Fractions of a second were cut off when it was set.
            doc.setCreated(OffsetDateTime.of(2026, 5, 6, 7, 8, 9, 999_000_000, PLUS_8));
            assertEquals(doc.getCreated(), OffsetDateTime.of(2026, 5, 6, 7, 8, 9, 0, PLUS_8));

            // The ends of the accepted years parse too.
            doc.setCreated(OffsetDateTime.of(1, 1, 1, 0, 0, 0, 0, UTC));
            assertEquals(doc.getCreated(), OffsetDateTime.of(1, 1, 1, 0, 0, 0, 0, UTC));
            doc.setCreated(OffsetDateTime.of(9999, 12, 31, 23, 59, 59, 0, PLUS_8));
            assertEquals(doc.getCreated(), OffsetDateTime.of(9999, 12, 31, 23, 59, 59, 0, PLUS_8));

            doc.setCreated(null);
            assertNull(doc.getCreated());
            assertNull(doc.getMetadata(MetadataField.CREATED));
            assertEquals(doc.getModified(), OffsetDateTime.of(2026, 11, 30, 1, 2, 3, 0, UTC));
        }
    }

    @Test
    public void pageTextReadsAsWrittenWithoutExpandingPlaceholders() {
        try (PdfDocument doc = new PdfDocument()) {
            String text = "Page {page} of {pages} {{braces}} " + EMOJI;
            doc.setPageText(PageSlot.HEADER_RIGHT, text);
            doc.setPageText(PageSlot.FOOTER_LEFT, "left");
            assertEquals(doc.getPageText(PageSlot.HEADER_RIGHT), text);
            assertEquals(doc.getPageText(PageSlot.FOOTER_LEFT), "left");
            assertNull(doc.getPageText(PageSlot.HEADER_LEFT));
            assertNull(doc.getPageText(PageSlot.FOOTER_RIGHT));
            doc.setPageText(PageSlot.HEADER_RIGHT, "");
            assertNull(doc.getPageText(PageSlot.HEADER_RIGHT));
            assertEquals(doc.getPageText(PageSlot.FOOTER_LEFT), "left");
        }
    }

    @Test
    public void bandStyleReadsBuiltInFacesAndTheVeryObjectOfAnAddedFont() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPageBandStyle(PageBand.HEADER, Font.COURIER_BOLD, 14.5f);
            assertEquals(doc.getPageBandStyle(PageBand.HEADER), new BandStyle(Font.COURIER_BOLD, 14.5f));
            assertEquals(doc.getPageBandStyle(PageBand.FOOTER), new BandStyle(Font.HELVETICA, 9f));

            CustomFont first = doc.addFont(fontBytes());
            CustomFont second = doc.addFont(fontBytes());
            doc.setPageBandStyle(PageBand.FOOTER, first, 11f);
            doc.setPageBandStyle(PageBand.HEADER, second, 12.5f);
            BandStyle footer = doc.getPageBandStyle(PageBand.FOOTER);
            BandStyle header = doc.getPageBandStyle(PageBand.HEADER);
            assertSame(footer.font(), first);
            assertEquals(footer.size(), 11f);
            assertSame(header.font(), second);
            assertEquals(header.size(), 12.5f);
            // The object that comes back works where the setter takes it.
            doc.setPageBandStyle(PageBand.HEADER, (CustomFont) footer.font(), 8f);
            assertSame(doc.getPageBandStyle(PageBand.HEADER).font(), first);

            doc.setPageBandStyle(PageBand.FOOTER, Font.HELVETICA_BOLD, 20f);
            assertEquals(doc.getPageBandStyle(PageBand.FOOTER), new BandStyle(Font.HELVETICA_BOLD, 20f));

            // A refused size leaves the old style readable.
            code(Native.ERR_ARG, () -> doc.setPageBandStyle(PageBand.FOOTER, Font.COURIER, 25f));
            assertEquals(doc.getPageBandStyle(PageBand.FOOTER), new BandStyle(Font.HELVETICA_BOLD, 20f));
        }
    }

    @Test
    public void pdfaPdfUaAndEncryptionReadBackAndNeverShowAPassword() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPdfa(PdfaLevel.A4);
            assertSame(doc.getPdfa(), PdfaLevel.A4);
            assertSame(doc.getPdfUa(), PdfUaLevel.OFF);
            doc.setPdfUa(PdfUaLevel.UA2);
            assertSame(doc.getPdfUa(), PdfUaLevel.UA2);
            doc.setPdfa(PdfaLevel.OFF);
            assertSame(doc.getPdfa(), PdfaLevel.OFF);
            assertSame(doc.getPdfUa(), PdfUaLevel.UA2);
            doc.setPdfUa(PdfUaLevel.OFF);
            assertSame(doc.getPdfUa(), PdfUaLevel.OFF);

            doc.setEncryption("user-secret-1", "owner-secret-2", EnumSet.of(Permission.PRINT, Permission.COPY));
            EncryptionInfo info = doc.getEncryption();
            assertTrue(info.enabled());
            assertEquals(info.permissions(), EnumSet.of(Permission.PRINT, Permission.COPY));
            assertFalse(info.toString().contains("secret"), info.toString());
            expectThrows(UnsupportedOperationException.class, () -> info.permissions().add(Permission.MODIFY));

            // The accessibility bit is read as it was passed.
            doc.setEncryption("user-secret-1", "owner-secret-2", EnumSet.of(Permission.PRINT, Permission.ACCESSIBILITY));
            assertEquals(doc.getEncryption().permissions(), EnumSet.of(Permission.PRINT, Permission.ACCESSIBILITY));
            doc.setEncryption("user-secret-1", "owner-secret-2");
            assertEquals(doc.getEncryption().permissions(), Permission.all());

            // A refused call leaves the earlier setting readable.
            code(Native.ERR_CORE, () -> doc.setEncryption("same", "same", EnumSet.of(Permission.PRINT)));
            EncryptionInfo kept = doc.getEncryption();
            assertTrue(kept.enabled());
            assertEquals(kept.permissions(), Permission.all());

            doc.clearEncryption();
            EncryptionInfo off = doc.getEncryption();
            assertFalse(off.enabled());
            assertTrue(off.permissions().isEmpty());
        }
    }

    @Test
    public void fontNamesOfBuiltInAndAddedFonts() {
        try (PdfDocument doc = new PdfDocument(); PdfDocument other = new PdfDocument()) {
            assertEquals(doc.fontName(Font.HELVETICA), "Helvetica");
            assertEquals(doc.fontName(Font.HELVETICA_BOLD), "Helvetica-Bold");
            assertEquals(doc.fontName(Font.COURIER), "Courier");
            assertEquals(doc.fontName(Font.COURIER_BOLD), "Courier-Bold");
            CustomFont font = doc.addFont(fontBytes());
            assertEquals(doc.fontName(font), "PdfgenTest-Regular");
            CustomFont foreign = other.addFont(fontBytes());
            expectThrows(IllegalArgumentException.class, () -> doc.fontName(foreign));
            expectThrows(NullPointerException.class, () -> doc.fontName((Font) null));
            expectThrows(NullPointerException.class, () -> doc.fontName((CustomFont) null));
        }
    }

    @Test
    public void textWidthOfBuiltInFacesIsTheSumOfTheAfmAdvances() {
        try (PdfDocument doc = new PdfDocument()) {
            // Helvetica: H 722 + e 556 + l 222 + l 222 + o 556 = 2278.
            assertWidth(doc.textWidth("Hello", Font.HELVETICA, 12f), 27.336f);
            assertWidth(doc.textWidth("Hello"), 27.336f);
            assertWidth(doc.textWidth("Hello", Font.HELVETICA_BOLD, 10f), 24.45f);
            assertWidth(doc.textWidth("Hello", Font.COURIER, 10f), 30f);
            assertWidth(doc.textWidth("Hello", Font.COURIER_BOLD, 20f), 60f);
            assertWidth(doc.textWidth("", Font.HELVETICA, 12f), 0f);
            // Latin-1 is itself: e acute is 556 in Helvetica and 600 in Courier.
            assertWidth(doc.textWidth("\u00e9", Font.HELVETICA, 1000f), 556f);
            assertWidth(doc.textWidth("\u00e9", Font.COURIER_BOLD, 1000f), 600f);
        }
    }

    @Test
    public void aCharacterOutsideWinAnsiMeasuresAsAQuestionMarkOncePerCharacter() {
        try (PdfDocument doc = new PdfDocument()) {
            assertWidth(doc.textWidth("?", Font.HELVETICA, 1000f), 556f);
            assertWidth(doc.textWidth("?", Font.HELVETICA_BOLD, 1000f), 611f);
            for (String c : new String[] {"\u20ac", "\u2014", "\u4e2d", "\u0416", EMOJI, "\n", "\t", "\u0085", "\u007f"}) {
                assertWidth(doc.textWidth("a" + c + "b", Font.HELVETICA, 1000f), 3 * 556f);
            }
            // A surrogate pair is one character, not two.
            assertWidth(doc.textWidth(EMOJI, Font.HELVETICA_BOLD, 1000f), 611f);
            assertWidth(doc.textWidth("\u4e2d\u0416", Font.HELVETICA_BOLD, 1000f), 2 * 611f);
        }
    }

    @Test
    public void textWidthInAnAddedFontUsesItsOwnAdvances() {
        try (PdfDocument doc = new PdfDocument()) {
            CustomFont font = doc.addFont(fontBytes());
            // The fixture font: A 600, B 650, C 700, space 300, W 1000, i 100, Cyrillic zhe 800, CJK zhong 1000,
            // U+1F600 900, and 500 for glyph 0, which stands for a character it has no glyph for.
            assertWidth(doc.textWidth("ABC", font, 10f), 19.5f);
            assertWidth(doc.textWidth("A W i", font, 1000f), 600f + 300f + 1000f + 300f + 100f);
            assertWidth(doc.textWidth("\u0416\u4e2d", font, 1000f), 1800f);
            assertWidth(doc.textWidth("Z", font, 1000f), 500f);
            assertWidth(doc.textWidth("AZ", font, 10f), 11f);
            // A character outside the BMP is one character, mapped or not.
            assertWidth(doc.textWidth(EMOJI, font, 1000f), 900f);
            assertWidth(doc.textWidth("\ud83d\ude01", font, 1000f), 500f);
            assertNotEquals(doc.textWidth("ABC", Font.HELVETICA, 10f), doc.textWidth("ABC", font, 10f), TOLERANCE);
        }
    }

    @Test
    public void textWidthErrorPaths() {
        try (PdfDocument doc = new PdfDocument(); PdfDocument other = new PdfDocument()) {
            for (float bad : new float[] {0f, -1f, Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY}) {
                code(Native.ERR_ARG, () -> doc.textWidth("x", Font.HELVETICA, bad));
            }
            // A finite size whose width overflows an f32 is an error, never an infinity.
            PdfException e = code(Native.ERR_ARG, () -> doc.textWidth("W".repeat(10), Font.HELVETICA, Float.MAX_VALUE));
            assertTrue(e.getMessage().contains("not finite"), e.getMessage());

            CustomFont foreign = other.addFont(fontBytes());
            expectThrows(IllegalArgumentException.class, () -> doc.textWidth("A", foreign, 10f));
            expectThrows(NullPointerException.class, () -> doc.textWidth("A", (Font) null, 10f));
            expectThrows(NullPointerException.class, () -> doc.textWidth("A", (CustomFont) null, 10f));
            expectThrows(NullPointerException.class, () -> doc.textWidth(null));
            expectThrows(IllegalArgumentException.class, () -> doc.textWidth("a\0b"));
        }
    }

    @Test
    public void readersRejectANullSelector() {
        try (PdfDocument doc = new PdfDocument()) {
            expectThrows(NullPointerException.class, () -> doc.getMetadata(null));
            expectThrows(NullPointerException.class, () -> doc.getPageText(null));
            expectThrows(NullPointerException.class, () -> doc.getPageBandStyle(null));
        }
    }

    @Test
    public void everyReaderThrowsOnAClosedDocument() {
        PdfDocument doc = new PdfDocument();
        CustomFont font = doc.addFont(fontBytes());
        doc.close();
        List<Runnable> calls = List.of(doc::getPage, () -> doc.getMetadata(MetadataField.TITLE), doc::getCreated,
                doc::getModified, () -> doc.getPageText(PageSlot.HEADER_LEFT),
                () -> doc.getPageBandStyle(PageBand.HEADER), doc::getPageNumbering, doc::getPdfa, doc::getPdfUa,
                doc::getEncryption, () -> doc.fontName(Font.HELVETICA), () -> doc.fontName(font),
                () -> doc.textWidth("x"), () -> doc.textWidth("x", Font.HELVETICA, 12f),
                () -> doc.textWidth("x", font, 12f));
        for (int i = 0; i < calls.size(); i++) {
            IllegalStateException e = expectThrows(IllegalStateException.class, calls.get(i)::run);
            assertTrue(e.getMessage().contains("closed"), "call " + i + ": " + e.getMessage());
        }
    }
}
