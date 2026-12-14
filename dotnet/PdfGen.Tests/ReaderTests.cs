using Xunit;

namespace PdfGen.Tests;

// The readers of PdfDocument (GetPage, GetMetadata, ..., GetFontName, TextWidth), through the native library. Nothing
// here renders a file, so no scratch files.
public partial class PdfTests
{
    private static void AssertWidth(float expected, float actual) =>
        Assert.True(Math.Abs(expected - actual) <= 0.001f, $"expected {expected}, got {actual}");

    [Fact]
    public void ReadersReturnTheirDefaultsOnANewDocument()
    {
        using var doc = new PdfDocument();
        Assert.Equal(new PdfPageSetup(595f, 842f, 50f, 50f, 50f, 50f), doc.GetPage());
        foreach (var field in Enum.GetValues<PdfMetadataField>())
            Assert.Null(doc.GetMetadata(field));
        Assert.Null(doc.GetCreated());
        Assert.Null(doc.GetModified());
        foreach (var slot in Enum.GetValues<PdfPageSlot>())
            Assert.Null(doc.GetPageText(slot));
        foreach (var band in Enum.GetValues<PdfBand>())
            Assert.Equal(new PdfBandStyle(PdfFont.Helvetica, 9f), doc.GetPageBandStyle(band));
        Assert.Equal(new PdfPageNumbering(1, false), doc.GetPageNumbering());
        Assert.Equal(PdfaLevel.Off, doc.GetPdfa());
        Assert.Equal(PdfUaLevel.Off, doc.GetPdfUa());
        Assert.Equal(new PdfEncryptionInfo(false, PdfPermissions.None), doc.GetEncryption());
    }

    [Fact]
    public void GetPageReadsWhatSetPageSet()
    {
        using var doc = new PdfDocument();
        doc.SetPage(300f, 400.5f, 10f, 20f, 30.25f, 40f);
        Assert.Equal(new PdfPageSetup(300f, 400.5f, 10f, 20f, 30.25f, 40f), doc.GetPage());
        // A refused page leaves the old one readable.
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(10f, 400f, 10f, 10f, 10f, 10f)).Code);
        Assert.Equal(new PdfPageSetup(300f, 400.5f, 10f, 20f, 30.25f, 40f), doc.GetPage());
    }

    [Fact]
    public void MetadataReadsBackEachFieldExactlyAndUnsetIsNull()
    {
        using var doc = new PdfDocument();
        // A different text per field: a wrong field id would show as a swap. Non-BMP characters take two UTF-16 units
        // and four UTF-8 bytes; the newline and TAB are allowed control characters.
        var title = "Gr\u00fc\u00dfe \U0001F600 \u4E2D\u6587 \U0001D11E";
        var values = new Dictionary<PdfMetadataField, string>
        {
            [PdfMetadataField.Title] = title,
            [PdfMetadataField.Author] = "Ada \"Countess\" Lovelace\r\n\tLondon",
            [PdfMetadataField.Subject] = "line one\nline two",
            [PdfMetadataField.Keywords] = "a, b, \U0001F4C4",
            [PdfMetadataField.Creator] = "creator",
            [PdfMetadataField.Producer] = "producer",
            [PdfMetadataField.Language] = "en-GB",
        };
        foreach (var (field, value) in values) doc.SetMetadata(field, value);
        foreach (var (field, value) in values) Assert.Equal(value, doc.GetMetadata(field));
        Assert.Null(doc.GetMetadata(PdfMetadataField.Created));
        Assert.Null(doc.GetMetadata(PdfMetadataField.Modified));

        // Empty and null clear a field; the others stay.
        doc.SetMetadata(PdfMetadataField.Title, "");
        Assert.Null(doc.GetMetadata(PdfMetadataField.Title));
        doc.SetMetadata(PdfMetadataField.Author, null);
        Assert.Null(doc.GetMetadata(PdfMetadataField.Author));
        Assert.Equal("producer", doc.GetMetadata(PdfMetadataField.Producer));

        // A text of 64 KiB (the limit) comes back whole.
        var big = new string('x', 65536);
        doc.SetMetadata(PdfMetadataField.Subject, big);
        Assert.Equal(big, doc.GetMetadata(PdfMetadataField.Subject));

        // A refused value keeps the old one.
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Language, "not a tag!")).Code);
        Assert.Equal("en-GB", doc.GetMetadata(PdfMetadataField.Language));
    }

    [Fact]
    public void DatesReadBackWithTheirOffsetNotConvertedToUtc()
    {
        using var doc = new PdfDocument();
        var created = new DateTimeOffset(2026, 11, 29, 14, 45, 26, TimeSpan.FromHours(8));
        var modified = new DateTimeOffset(2025, 1, 2, 3, 4, 5, new TimeSpan(-5, -30, 0));
        doc.SetCreated(created).SetModified(modified);

        var c = doc.GetCreated()!.Value;
        Assert.Equal(created.DateTime, c.DateTime);
        Assert.Equal(TimeSpan.FromHours(8), c.Offset);
        var m = doc.GetModified()!.Value;
        Assert.Equal(modified.DateTime, m.DateTime);
        Assert.Equal(new TimeSpan(-5, -30, 0), m.Offset);
        Assert.Equal("2026-11-29T14:45:26+08:00", doc.GetMetadata(PdfMetadataField.Created));
        Assert.Equal("2025-01-02T03:04:05-05:30", doc.GetMetadata(PdfMetadataField.Modified));

        // A zero offset is Z whichever way it was written; fractional seconds were truncated by the setter.
        doc.SetCreated(new DateTimeOffset(2026, 1, 2, 3, 4, 5, 999, TimeSpan.Zero));
        Assert.Equal("2026-01-02T03:04:05Z", doc.GetMetadata(PdfMetadataField.Created));
        Assert.Equal(new DateTimeOffset(2026, 1, 2, 3, 4, 5, TimeSpan.Zero), doc.GetCreated());
        Assert.Equal(TimeSpan.Zero, doc.GetCreated()!.Value.Offset);
        doc.SetMetadata(PdfMetadataField.Modified, "2026-06-07T08:09:10+00:00");
        Assert.Equal("2026-06-07T08:09:10Z", doc.GetMetadata(PdfMetadataField.Modified));
        Assert.Equal(TimeSpan.Zero, doc.GetModified()!.Value.Offset);

        // What a reader returns is what the setter accepts, offset included.
        using var other = new PdfDocument();
        other.SetCreated(doc.GetCreated()).SetModified(m);
        other.SetMetadata(PdfMetadataField.Created, doc.GetMetadata(PdfMetadataField.Created));
        Assert.Equal(doc.GetMetadata(PdfMetadataField.Created), other.GetMetadata(PdfMetadataField.Created));
        Assert.Equal("2025-01-02T03:04:05-05:30", other.GetMetadata(PdfMetadataField.Modified));

        doc.SetCreated(null).SetModified(null);
        Assert.Null(doc.GetCreated());
        Assert.Null(doc.GetModified());
    }

    [Fact]
    public void ADateADateTimeOffsetCannotHoldThrowsFormatExceptionAndStaysReadableAsText()
    {
        using var doc = new PdfDocument();
        // The library takes offsets up to 23:59 and the year 1; a DateTimeOffset holds neither of these two.
        doc.SetMetadata(PdfMetadataField.Created, "2026-11-29T14:45:26+20:00");
        doc.SetMetadata(PdfMetadataField.Modified, "0001-01-01T00:00:00+08:00");
        Assert.Throws<FormatException>(() => doc.GetCreated());
        Assert.Throws<FormatException>(() => doc.GetModified());
        Assert.Equal("2026-11-29T14:45:26+20:00", doc.GetMetadata(PdfMetadataField.Created));
        Assert.Equal("0001-01-01T00:00:00+08:00", doc.GetMetadata(PdfMetadataField.Modified));
    }

    [Fact]
    public void PageTextReadsBackEverySlotAsWrittenWithoutExpandingPlaceholders()
    {
        using var doc = new PdfDocument();
        var texts = new Dictionary<PdfPageSlot, string>
        {
            [PdfPageSlot.HeaderLeft] = "Quarterly Report \u00e9",
            [PdfPageSlot.HeaderCenter] = "Page {page} of {pages}",
            [PdfPageSlot.HeaderRight] = "{{literal}} \U0001F600",
            [PdfPageSlot.FooterLeft] = "left",
            [PdfPageSlot.FooterCenter] = "{page}",
            [PdfPageSlot.FooterRight] = "right",
        };
        foreach (var (slot, text) in texts) doc.SetPageText(slot, text);
        foreach (var (slot, text) in texts) Assert.Equal(text, doc.GetPageText(slot));

        doc.SetPageText(PdfPageSlot.HeaderCenter, "");
        Assert.Null(doc.GetPageText(PdfPageSlot.HeaderCenter));
        doc.SetPageText(PdfPageSlot.FooterLeft, null);
        Assert.Null(doc.GetPageText(PdfPageSlot.FooterLeft));
        Assert.Equal("right", doc.GetPageText(PdfPageSlot.FooterRight));

        // A refused text keeps the old one.
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageText(PdfPageSlot.FooterRight, "{bad}")).Code);
        Assert.Equal("right", doc.GetPageText(PdfPageSlot.FooterRight));
    }

    [Fact]
    public void BandStyleReadsBackBuiltInFacesAndTheVeryObjectOfAnAddedFont()
    {
        using var doc = new PdfDocument();
        foreach (var face in Enum.GetValues<PdfFont>())
        {
            doc.SetPageBandStyle(PdfBand.Header, face, 10.5f);
            var style = doc.GetPageBandStyle(PdfBand.Header);
            Assert.Equal(face, Assert.IsType<PdfFont>(style.Font));
            Assert.Equal(10.5f, style.Size);
        }
        // The footer was not touched by the header's style.
        Assert.Equal(new PdfBandStyle(PdfFont.Helvetica, 9f), doc.GetPageBandStyle(PdfBand.Footer));

        var bytes = FixtureFont();
        var first = doc.AddFont(bytes);
        var second = doc.AddFont(bytes);
        doc.SetPageBandStyle(PdfBand.Header, first, 12f).SetPageBandStyle(PdfBand.Footer, second, 7f);
        Assert.Same(first, doc.GetPageBandStyle(PdfBand.Header).Font);
        Assert.Same(second, doc.GetPageBandStyle(PdfBand.Footer).Font);
        Assert.Equal(12f, doc.GetPageBandStyle(PdfBand.Header).Size);
        Assert.Equal(7f, doc.GetPageBandStyle(PdfBand.Footer).Size);

        // Back to a built-in face; a refused size keeps what was set.
        doc.SetPageBandStyle(PdfBand.Header, PdfFont.CourierBold, 8f);
        Assert.Equal(PdfFont.CourierBold, doc.GetPageBandStyle(PdfBand.Header).Font);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle(PdfBand.Header, PdfFont.Courier, 0f)).Code);
        Assert.Equal(new PdfBandStyle(PdfFont.CourierBold, 8f), doc.GetPageBandStyle(PdfBand.Header));
    }

    [Fact]
    public void PageNumberingReadsBackAndKeepsTheOldValuesWhenRefused()
    {
        using var doc = new PdfDocument();
        doc.SetPageNumbering(5, true);
        Assert.Equal(new PdfPageNumbering(5, true), doc.GetPageNumbering());
        doc.SetPageNumbering(1_000_000, false);
        Assert.Equal(new PdfPageNumbering(1_000_000, false), doc.GetPageNumbering());
        doc.SetPageNumbering(0, true);
        Assert.Equal(new PdfPageNumbering(0, true), doc.GetPageNumbering());
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageNumbering(1_000_001, false)).Code);
        Assert.Equal(new PdfPageNumbering(0, true), doc.GetPageNumbering());
    }

    [Fact]
    public void PdfaAndPdfUaLevelsReadBackIndependently()
    {
        using var doc = new PdfDocument();
        doc.SetPdfa(PdfaLevel.A4);
        Assert.Equal(PdfaLevel.A4, doc.GetPdfa());
        Assert.Equal(PdfUaLevel.Off, doc.GetPdfUa());
        doc.SetPdfUa(PdfUaLevel.Ua2);
        Assert.Equal(PdfUaLevel.Ua2, doc.GetPdfUa());
        Assert.Equal(PdfaLevel.A4, doc.GetPdfa());
        doc.SetPdfa(PdfaLevel.Off);
        Assert.Equal(PdfaLevel.Off, doc.GetPdfa());
        Assert.Equal(PdfUaLevel.Ua2, doc.GetPdfUa());
        doc.SetPdfUa(PdfUaLevel.Off);
        Assert.Equal(PdfUaLevel.Off, doc.GetPdfUa());

        // A refused level keeps the old one.
        doc.SetPdfa(PdfaLevel.A4).SetPdfUa(PdfUaLevel.Ua2);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPdfa((PdfaLevel)3)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPdfUa((PdfUaLevel)1)).Code);
        Assert.Equal(PdfaLevel.A4, doc.GetPdfa());
        Assert.Equal(PdfUaLevel.Ua2, doc.GetPdfUa());
    }

    [Fact]
    public void EncryptionReadsBackLevelAndPermissionsAsPassedAndNeverThePasswords()
    {
        using var doc = new PdfDocument();
        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print | PdfPermissions.Copy);
        var info = doc.GetEncryption();
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.Print | PdfPermissions.Copy), info);
        // The record carries no password, and neither does its text form.
        Assert.DoesNotContain(UserPw, info.ToString());
        Assert.DoesNotContain(OwnerPw, info.ToString());

        doc.SetEncryption(UserPw, OwnerPw);
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.All), doc.GetEncryption());
        // None is a valid request (the owner password is what lifts it); Accessibility reads back only if it was passed.
        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.None);
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.None), doc.GetEncryption());
        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print | PdfPermissions.Accessibility);
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.Print | PdfPermissions.Accessibility), doc.GetEncryption());
        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print);
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.Print), doc.GetEncryption());

        // A refused call leaves the previous settings readable: here an empty user password with every right
        // protects nothing, and a bit that is no permission is out of range.
        Assert.Equal(-4, Assert.Throws<PdfException>(() => doc.SetEncryption("", "", PdfPermissions.All)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetEncryption(UserPw, OwnerPw, (PdfPermissions)256)).Code);
        Assert.Equal(new PdfEncryptionInfo(true, PdfPermissions.Print), doc.GetEncryption());

        // Off again: no permissions are reported.
        doc.ClearEncryption();
        Assert.Equal(new PdfEncryptionInfo(false, PdfPermissions.None), doc.GetEncryption());
    }

    [Fact]
    public void FontNamesOfBuiltInAndAddedFonts()
    {
        using var doc = new PdfDocument();
        Assert.Equal("Helvetica", doc.GetFontName(PdfFont.Helvetica));
        Assert.Equal("Helvetica-Bold", doc.GetFontName(PdfFont.HelveticaBold));
        Assert.Equal("Courier", doc.GetFontName(PdfFont.Courier));
        Assert.Equal("Courier-Bold", doc.GetFontName(PdfFont.CourierBold));
        var bytes = FixtureFont();
        var a = doc.AddFont(bytes);
        var b = doc.AddFont(bytes);
        Assert.Equal("PdfgenTest-Regular", doc.GetFontName(a));
        Assert.Equal("PdfgenTest-Regular", doc.GetFontName(b));
    }

    [Fact]
    public void TextWidthOfBuiltInFacesIsTheSumOfTheAdvances()
    {
        using var doc = new PdfDocument();
        // Helvetica: H 722, e 556, l 222, l 222, o 556 = 2278. Helvetica-Bold: 722 + 556 + 278 + 278 + 611 = 2445.
        AssertWidth(27.336f, doc.TextWidth("Hello", PdfFont.Helvetica, 12f));
        AssertWidth(27.336f, doc.TextWidth("Hello"));
        AssertWidth(24.45f, doc.TextWidth("Hello", PdfFont.HelveticaBold, 10f));
        AssertWidth(30f, doc.TextWidth("Hello", PdfFont.Courier, 10f));
        AssertWidth(60f, doc.TextWidth("Hello", PdfFont.CourierBold, 20f));
        AssertWidth(0f, doc.TextWidth("", PdfFont.Helvetica, 12f));
        AssertWidth(556f + 278f + 556f, doc.TextWidth("a b", PdfFont.Helvetica, 1000f));
        // The width is linear in the size.
        AssertWidth(2f * doc.TextWidth("Hello", PdfFont.Helvetica, 6f), doc.TextWidth("Hello", PdfFont.Helvetica, 12f));
    }

    [Fact]
    public void TextWidthMeasuresACharacterOutsideWinAnsiAsAQuestionMarkOncePerCharacter()
    {
        using var doc = new PdfDocument();
        // Helvetica-Bold: ? is 611 and e acute 556, so a Latin-1 letter is not taken for a question mark.
        AssertWidth(611f, doc.TextWidth("?", PdfFont.HelveticaBold, 1000f));
        AssertWidth(556f, doc.TextWidth("\u00e9", PdfFont.HelveticaBold, 1000f));
        // Each of these is drawn as "?": the euro sign, a curly quote, an em dash, Cyrillic, CJK, an emoji (one
        // character although two UTF-16 units), a control character, U+0085 and DEL.
        foreach (var c in new[] { "\u20ac", "\u201c", "\u2014", "\u0416", "\u4E2D", "\U0001F600", "\t", "\n", "\u0085", "\u007f" })
        {
            AssertWidth(611f, doc.TextWidth(c, PdfFont.HelveticaBold, 1000f));
            AssertWidth(3 * 556f, doc.TextWidth("a" + c + "b", PdfFont.Helvetica, 1000f));
            AssertWidth(600f, doc.TextWidth(c, PdfFont.Courier, 1000f));
        }
        // A newline is one character, not a line break: the text is a single line.
        AssertWidth(556f + 556f + 556f, doc.TextWidth("a\nb", PdfFont.Helvetica, 1000f));
    }

    [Fact]
    public void TextWidthInAnAddedFontUsesItsOwnAdvances()
    {
        using var doc = new PdfDocument();
        var bytes = FixtureFont();
        var font = doc.AddFont(bytes);
        var again = doc.AddFont(bytes);
        // The fixture font: A 600, B 650, C 700, space 300, W 1000, i 100, Cyrillic zhe 800, CJK zhong 1000, U+1F600 900,
        // glyph 0 500.
        AssertWidth(19.5f, doc.TextWidth("ABC", font, 10f));
        AssertWidth(19.5f, doc.TextWidth("ABC", again, 10f));
        AssertWidth(600f + 300f + 1000f + 300f + 100f, doc.TextWidth("A W i", font, 1000f));
        AssertWidth(1800f, doc.TextWidth("\u0416\u4E2D", font, 1000f));
        AssertWidth(0f, doc.TextWidth("", font, 12f));
        // An astral character is one character: its glyph's advance once, not once per UTF-16 unit.
        AssertWidth(600f + 900f, doc.TextWidth("A\U0001F600", font, 1000f));
        // No glyph: the advance of glyph 0, once per character, not the "?" of a built-in face.
        AssertWidth(500f, doc.TextWidth("Z", font, 1000f));
        AssertWidth(11f, doc.TextWidth("AZ", font, 10f));
        AssertWidth(600f + 500f, doc.TextWidth("A\U0001F601", font, 1000f));
        AssertWidth(12f * 0.600f, doc.TextWidth("A", font));
        // The font selects the advances: the same text in a built-in face is another width.
        Assert.True(Math.Abs(doc.TextWidth("ABC", PdfFont.Helvetica, 10f) - 19.5f) > 0.1f);
    }

    [Fact]
    public void ReaderErrorsAreExceptionsAndALaterCallStillWorks()
    {
        using var doc = new PdfDocument();
        doc.SetMetadata(PdfMetadataField.Title, "kept");
        var ex = Assert.Throws<PdfException>(() => doc.GetMetadata((PdfMetadataField)9));
        Assert.Equal(-3, ex.Code);
        Assert.NotEmpty(ex.Message);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetMetadata((PdfMetadataField)(-1))).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetPageText((PdfPageSlot)6)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetPageBandStyle((PdfBand)2)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetFontName((PdfFont)99)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetFontName((PdfFont)(-1))).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.TextWidth("x", (PdfFont)99, 12f)).Code);
        foreach (var size in new[] { 0f, -1f, float.NaN, float.PositiveInfinity, float.NegativeInfinity })
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.TextWidth("x", PdfFont.Helvetica, size)).Code);
        // A finite size whose width is not finite is an error, not an infinity.
        var huge = Assert.Throws<PdfException>(() => doc.TextWidth(new string('W', 10), PdfFont.Helvetica, float.MaxValue));
        Assert.Equal(-3, huge.Code);
        Assert.Contains("finite", huge.Message);

        Assert.Equal("kept", doc.GetMetadata(PdfMetadataField.Title));
        AssertWidth(27.336f, doc.TextWidth("Hello"));
    }

    [Fact]
    public void ReadersRejectAFontOfAnotherDocumentOrNullArguments()
    {
        using var one = new PdfDocument();
        using var two = new PdfDocument();
        var font = one.AddFont(FixtureFont());
        Assert.Equal("font", Assert.Throws<ArgumentException>(() => two.GetFontName(font)).ParamName);
        Assert.Equal("font", Assert.Throws<ArgumentException>(() => two.TextWidth("A", font, 10f)).ParamName);
        Assert.Equal("PdfgenTest-Regular", one.GetFontName(font));
        AssertWidth(6f, one.TextWidth("A", font, 10f));

        Assert.Throws<ArgumentNullException>(() => one.GetFontName((PdfCustomFont)null!));
        Assert.Throws<ArgumentNullException>(() => one.TextWidth("A", (PdfCustomFont)null!, 10f));
        Assert.Throws<ArgumentNullException>(() => one.TextWidth(null!, PdfFont.Helvetica, 10f));
        Assert.Throws<ArgumentNullException>(() => one.TextWidth(null!, font, 10f));
        // A NUL would end the C string early and measure only the text before it.
        Assert.Equal("text", Assert.Throws<ArgumentException>(() => one.TextWidth("a\0b", PdfFont.Helvetica, 10f)).ParamName);
        Assert.Equal("text", Assert.Throws<ArgumentException>(() => one.TextWidth("a\0b", font, 10f)).ParamName);
    }

    [Fact]
    public void ReadersOfADisposedDocumentThrowObjectDisposedException()
    {
        var doc = new PdfDocument();
        var font = doc.AddFont(FixtureFont());
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.GetPage());
        Assert.Throws<ObjectDisposedException>(() => doc.GetMetadata(PdfMetadataField.Title));
        Assert.Throws<ObjectDisposedException>(() => doc.GetCreated());
        Assert.Throws<ObjectDisposedException>(() => doc.GetModified());
        Assert.Throws<ObjectDisposedException>(() => doc.GetPageText(PdfPageSlot.HeaderLeft));
        Assert.Throws<ObjectDisposedException>(() => doc.GetPageBandStyle(PdfBand.Header));
        Assert.Throws<ObjectDisposedException>(() => doc.GetPageNumbering());
        Assert.Throws<ObjectDisposedException>(() => doc.GetPdfa());
        Assert.Throws<ObjectDisposedException>(() => doc.GetPdfUa());
        Assert.Throws<ObjectDisposedException>(() => doc.GetEncryption());
        Assert.Throws<ObjectDisposedException>(() => doc.GetFontName(PdfFont.Helvetica));
        Assert.Throws<ObjectDisposedException>(() => doc.GetFontName(font));
        Assert.Throws<ObjectDisposedException>(() => doc.TextWidth("x"));
        Assert.Throws<ObjectDisposedException>(() => doc.TextWidth("x", font, 12f));
    }
}
