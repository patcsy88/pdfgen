package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.nio.charset.StandardCharsets;
import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import org.testng.annotations.Test;

public class MetadataTest {
    private static final ZoneOffset UTC = ZoneOffset.UTC;
    private static final ZoneOffset PLUS_8 = ZoneOffset.ofHours(8);

    /** A one-line document; the metadata is set by {@code build}. Checked with qpdf and written to test-output/. */
    private static byte[] render(String name, java.util.function.Consumer<PdfDocument> build) {
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("metadata");
            build.accept(doc);
            byte[] pdf = doc.render();
            checked(name, pdf);
            return pdf;
        }
    }

    /** The PDF as Latin-1 text: one char per byte, so ASCII markers are found as they are. */
    private static String latin1(byte[] pdf) {
        return new String(pdf, StandardCharsets.ISO_8859_1);
    }

    private static boolean hasUtf8(byte[] pdf, String text) {
        return Support.contains(pdf, text.getBytes(StandardCharsets.UTF_8));
    }

    private static void assertRejected(Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), Native.ERR_ARG);
        assertFalse(e.getMessage().isEmpty());
    }

    @Test
    public void everyFieldAndBothDatesAreWritten() {
        byte[] pdf = render("metadata-all.pdf", doc -> {
            assertSame(doc.setMetadata(MetadataField.TITLE, "The Title"), doc);
            doc.setMetadata(MetadataField.AUTHOR, "An Author");
            doc.setMetadata(MetadataField.SUBJECT, "A Subject");
            doc.setMetadata(MetadataField.KEYWORDS, "one, two");
            doc.setMetadata(MetadataField.CREATOR, "The Creator Tool");
            doc.setMetadata(MetadataField.PRODUCER, "The Producer");
            doc.setMetadata(MetadataField.LANGUAGE, "en-GB");
            doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, PLUS_8));
            doc.setModified(OffsetDateTime.of(2026, 11, 30, 1, 2, 3, 0, UTC));
        });
        String s = latin1(pdf);
        assertTrue(s.contains("<?xpacket begin="));
        assertTrue(s.contains("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">The Title</rdf:li></rdf:Alt></dc:title>"));
        assertTrue(s.contains("<dc:creator><rdf:Seq><rdf:li>An Author</rdf:li></rdf:Seq></dc:creator>"));
        assertTrue(s.contains(">A Subject</rdf:li></rdf:Alt></dc:description>"));
        assertTrue(s.contains("<pdf:Keywords>one, two</pdf:Keywords>"));
        assertTrue(s.contains("<xmp:CreatorTool>The Creator Tool</xmp:CreatorTool>"));
        assertTrue(s.contains("<pdf:Producer>The Producer</pdf:Producer>"));
        assertTrue(s.contains("<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>"));
        assertTrue(s.contains("<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>"));
        assertTrue(s.contains("<xmp:ModifyDate>2026-11-30T01:02:03Z</xmp:ModifyDate>"));
        assertTrue(s.contains("<xmp:MetadataDate>2026-11-30T01:02:03Z</xmp:MetadataDate>"));
        assertTrue(s.contains("/CreationDate (D:20261129144526+08'00)"));
        assertTrue(s.contains("/ModDate (D:20261130010203Z)"));
        assertTrue(s.contains("/Lang (en-GB)"));
        assertTrue(s.contains("/Metadata "));
        assertTrue(s.contains("/Info "));
    }

    @Test
    public void nullAndEmptyClearAFieldAndClearingEverythingRemovesTheMetadataObjects() {
        byte[] pdf = render("metadata-clear-one.pdf", doc -> {
            doc.setMetadata(MetadataField.TITLE, "Gone");
            doc.setMetadata(MetadataField.AUTHOR, "Gone too");
            doc.setMetadata(MetadataField.KEYWORDS, "stays");
            doc.setMetadata(MetadataField.TITLE, null);
            doc.setMetadata(MetadataField.AUTHOR, "");
        });
        String s = latin1(pdf);
        assertFalse(s.contains("<dc:title>"));
        assertFalse(s.contains("Gone"));
        assertFalse(s.contains("<dc:creator>"));
        assertTrue(s.contains("<pdf:Keywords>stays</pdf:Keywords>"));

        for (String clear : new String[] {null, ""}) {
            byte[] bare = render("metadata-clear-all.pdf", doc -> {
                for (MetadataField f : MetadataField.values()) {
                    if (f == MetadataField.CREATED || f == MetadataField.MODIFIED) {
                        doc.setMetadata(f, "2026-11-29T14:45:26Z");
                    } else if (f == MetadataField.LANGUAGE) {
                        doc.setMetadata(f, "de");
                    } else {
                        doc.setMetadata(f, "value");
                    }
                }
                for (MetadataField f : MetadataField.values()) {
                    doc.setMetadata(f, clear);
                }
            });
            String b = latin1(bare);
            assertFalse(b.contains("<?xpacket"), "xpacket left after clearing with " + clear);
            assertFalse(b.contains("/Metadata"));
            assertFalse(b.contains("/Info"));
            assertFalse(b.contains("/Lang"));
            assertFalse(b.contains("/CreationDate"));
            assertFalse(b.contains("/ModDate"));
        }

        byte[] never = render("metadata-never-set.pdf", doc -> { });
        String n = latin1(never);
        assertFalse(n.contains("<?xpacket"));
        assertFalse(n.contains("/Info"));
    }

    @Test
    public void typedDatesCoverOffsetsZeroAndFractionTruncation() {
        byte[] pdf = render("metadata-dates.pdf", doc -> {
            // Truncated, not rounded: .999999999 s stays :26.
            doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 999_999_999, PLUS_8));
            doc.setModified(OffsetDateTime.of(2026, 1, 2, 3, 4, 5, 0, ZoneOffset.ofHoursMinutes(-5, -30)));
        });
        String s = latin1(pdf);
        assertTrue(s.contains("<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>"));
        assertTrue(s.contains("/CreationDate (D:20261129144526+08'00)"));
        assertTrue(s.contains("<xmp:ModifyDate>2026-01-02T03:04:05-05:30</xmp:ModifyDate>"));
        assertTrue(s.contains("/ModDate (D:20260102030405-05'30)"));

        pdf = render("metadata-dates-zero.pdf", doc -> {
            doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 500_000_000, UTC));
            doc.setModified(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, ZoneOffset.ofHours(0)));
        });
        s = latin1(pdf);
        assertTrue(s.contains("<xmp:CreateDate>2026-11-29T14:45:26Z</xmp:CreateDate>"));
        assertTrue(s.contains("/CreationDate (D:20261129144526Z)"));
        assertTrue(s.contains("/ModDate (D:20261129144526Z)"));

        // An offset with seconds is cut to whole minutes at the same instant: 12:00:00+05:30:15 = 11:59:45+05:30.
        pdf = render("metadata-dates-offset-seconds.pdf", doc -> doc.setCreated(
                OffsetDateTime.of(2026, 11, 29, 12, 0, 0, 0, ZoneOffset.ofTotalSeconds(5 * 3600 + 30 * 60 + 15))));
        assertTrue(latin1(pdf).contains("<xmp:CreateDate>2026-11-29T11:59:45+05:30</xmp:CreateDate>"));

        // Years are zero-padded to four digits.
        pdf = render("metadata-dates-year.pdf", doc -> doc.setCreated(OffsetDateTime.of(1, 2, 3, 4, 5, 6, 0, UTC)));
        assertTrue(latin1(pdf).contains("<xmp:CreateDate>0001-02-03T04:05:06Z</xmp:CreateDate>"));
    }

    @Test
    public void datesAreAsciiUnderLocalesWithNonAsciiDigits() {
        java.util.Locale previous = java.util.Locale.getDefault();
        try {
            for (String tag : new String[] {"fa", "ar-EG-u-nu-arab"}) {
                java.util.Locale.setDefault(java.util.Locale.forLanguageTag(tag));
                byte[] pdf = render("metadata-dates-locale.pdf", doc -> {
                    doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, PLUS_8));
                    doc.setModified(OffsetDateTime.of(2026, 1, 2, 3, 4, 5, 0, ZoneOffset.ofHoursMinutes(-5, -30)));
                });
                String s = latin1(pdf);
                assertTrue(s.contains("<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>"), tag);
                assertTrue(s.contains("/CreationDate (D:20261129144526+08'00)"), tag);
                assertTrue(s.contains("<xmp:ModifyDate>2026-01-02T03:04:05-05:30</xmp:ModifyDate>"), tag);
            }
        } finally {
            java.util.Locale.setDefault(previous);
        }
    }

    @Test
    public void nullClearsTypedDates() {
        byte[] pdf = render("metadata-dates-cleared.pdf", doc -> {
            doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, UTC));
            doc.setModified(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, UTC));
            assertSame(doc.setCreated(null), doc);
            assertSame(doc.setModified(null), doc);
        });
        String s = latin1(pdf);
        assertFalse(s.contains("/CreationDate"));
        assertFalse(s.contains("/ModDate"));
        assertFalse(s.contains("<?xpacket"));
    }

    @Test
    public void yearsOutsideOneToNineThousandNineHundredNinetyNineComeBackAsNativeErrors() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setCreated(OffsetDateTime.of(2026, 11, 29, 14, 45, 26, 0, UTC));
            assertRejected(() -> doc.setCreated(OffsetDateTime.of(0, 1, 1, 0, 0, 0, 0, UTC)));
            assertRejected(() -> doc.setCreated(OffsetDateTime.of(10000, 1, 1, 0, 0, 0, 0, UTC)));
            assertRejected(() -> doc.setModified(OffsetDateTime.of(-1, 1, 1, 0, 0, 0, 0, UTC)));
            doc.addText("metadata");
            byte[] pdf = doc.render();
            checked("metadata-dates-bad-year.pdf", pdf);
            String s = latin1(pdf);
            assertTrue(s.contains("/CreationDate (D:20261129144526Z)"));
            assertFalse(s.contains("/ModDate"));
        }
    }

    @Test
    public void rejectedValuesAreArgumentErrorsAndKeepTheOldValue() {
        byte[] pdf = render("metadata-rejected.pdf", doc -> {
            doc.setMetadata(MetadataField.TITLE, "Old title");
            doc.setMetadata(MetadataField.LANGUAGE, "en-GB");
            doc.setMetadata(MetadataField.CREATED, "2026-11-29T14:45:26Z");
            assertRejected(() -> doc.setMetadata(MetadataField.TITLE, "bad\uffFEtitle"));
            assertRejected(() -> doc.setMetadata(MetadataField.TITLE, "bad\u0001title"));
            assertRejected(() -> doc.setMetadata(MetadataField.TITLE, "a".repeat(64 * 1024 + 1)));
            assertRejected(() -> doc.setMetadata(MetadataField.LANGUAGE, "en_GB"));
            assertRejected(() -> doc.setMetadata(MetadataField.LANGUAGE, "x"));
            assertRejected(() -> doc.setMetadata(MetadataField.CREATED, "2026-13-01T00:00:00Z"));
            assertRejected(() -> doc.setMetadata(MetadataField.CREATED, "2026-11-29"));
            assertRejected(() -> doc.setMetadata(MetadataField.CREATED, "2026-11-29T14:45:26.5Z"));
            assertRejected(() -> doc.setMetadata(MetadataField.MODIFIED, "yesterday"));
        });
        String s = latin1(pdf);
        assertTrue(s.contains(">Old title</rdf:li>"));
        assertFalse(s.contains("bad"));
        assertTrue(s.contains("<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>"));
        assertTrue(s.contains("/Lang (en-GB)"));
        assertTrue(s.contains("/CreationDate (D:20261129144526Z)"));
        assertFalse(s.contains("/ModDate"));
    }

    @Test
    public void aTextFieldOfExactly64KiBIsAccepted() {
        byte[] pdf = render("metadata-64k.pdf",
                doc -> doc.setMetadata(MetadataField.SUBJECT, "a".repeat(64 * 1024)));
        assertTrue(latin1(pdf).contains("<dc:description>"));
    }

    @Test
    public void nonLatinTextRoundTripsAsUtf8AndXmlSpecialCharactersAreEscaped() {
        String title = "T\u00ebst \u65e5\u672c\u8a9e \uD83D\uDE00";
        byte[] pdf = render("metadata-unicode.pdf", doc -> {
            doc.setMetadata(MetadataField.TITLE, title);
            doc.setMetadata(MetadataField.AUTHOR, "A & B <c> \"d\" 'e'");
        });
        assertTrue(hasUtf8(pdf, title), "UTF-8 title missing from the packet");
        String s = latin1(pdf);
        assertTrue(s.contains("A &amp; B &lt;c&gt; &quot;d&quot; &apos;e&apos;"), "escaped author missing");
        assertFalse(s.contains("A & B"));
        assertFalse(s.contains("<c>"));
    }

    @Test
    public void argumentChecksHappenBeforeTheNativeCall() {
        try (PdfDocument doc = new PdfDocument()) {
            expectThrows(NullPointerException.class, () -> doc.setMetadata(null, "x"));
            expectThrows(NullPointerException.class, () -> doc.setMetadata(null, null));
            expectThrows(IllegalArgumentException.class, () -> doc.setMetadata(MetadataField.TITLE, "a\0b"));
        }
    }

    @Test
    public void useAfterCloseBehavesLikeOtherCalls() {
        PdfDocument doc = new PdfDocument();
        doc.close();
        IllegalStateException e = expectThrows(IllegalStateException.class,
                () -> doc.setMetadata(MetadataField.TITLE, "x"));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.setMetadata(MetadataField.TITLE, null));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.setCreated(OffsetDateTime.of(2026, 1, 1, 0, 0, 0, 0, UTC)));
        assertTrue(e.getMessage().contains("closed"));
        e = expectThrows(IllegalStateException.class, () -> doc.setModified(null));
        assertTrue(e.getMessage().contains("closed"));
    }
}
