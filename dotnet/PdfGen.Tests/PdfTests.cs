using System.Diagnostics;
using System.Text;
using PdfGen;
using Xunit;

namespace PdfGen.Tests;

public class PdfTests
{
    // Validity check, same as the Rust tests: `qpdf --check` must exit 0.
    // qpdf is not a PDF 2.0 conformance validator; see core/tests/pdf.rs for the
    // clause-level checks and what they do not cover.
    private static (int Exit, string Output) Qpdf(params string[] args)
    {
        var psi = new ProcessStartInfo("qpdf")
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi) ?? throw new InvalidOperationException("could not start qpdf");
        var stderr = p.StandardError.ReadToEndAsync();
        var stdout = p.StandardOutput.ReadToEnd();
        p.WaitForExit();
        return (p.ExitCode, stdout + stderr.Result);
    }

    private static string CheckValid(string name, byte[] pdf)
    {
        var path = Path.Combine(AppContext.BaseDirectory, name);
        File.WriteAllBytes(path, pdf);
        var (exit, output) = Qpdf("--check", path);
        Assert.True(exit == 0, $"qpdf --check exited {exit}:\n{output}");
        Assert.DoesNotContain("WARNING", output);
        return path;
    }

    private static int PageCount(string path)
    {
        var (exit, output) = Qpdf("--show-npages", path);
        Assert.Equal(0, exit);
        return int.Parse(output.Trim());
    }

    [Fact]
    public void NativeVersionIsReported()
    {
        Assert.Matches(@"^\d+\.\d+\.\d+", PdfDocument.NativeVersion);
    }

    [Fact]
    public void FullReportIsValidPdf()
    {
        using var doc = new PdfDocument();
        doc.AddText("Quarterly Report", PdfFont.HelveticaBold, 20f)
           .AddText("caf\u00e9 (naïve) \u2603 snowman falls back to ?", PdfFont.Helvetica, 11f)
           .AddText("fixed width", PdfFont.Courier, 10f);

        using (var table = new PdfTable(new[] { 60f, 200f, 100f }, 10f))
        {
            table.SetHeader("ID", "Description", "Amount");
            for (int i = 0; i < 90; i++)
                table.AddRow($"R{i:000}", $"Line item {i} with a rather long description", $"{i * 7}.00");
            doc.AddTable(table);
        }

        var px = new byte[16 * 16 * 3];
        for (int i = 0; i < px.Length; i++) px[i] = (byte)(i * 3);
        doc.AddRawImage(16, 16, 3, px, 120f)
           .AddPageBreak()
           .AddText("last page", PdfFont.CourierBold, 12f);

        var pdf = doc.Render();
        Assert.StartsWith("%PDF-2.0", Encoding.ASCII.GetString(pdf, 0, 8));
        Assert.EndsWith("%%EOF\n", Encoding.ASCII.GetString(pdf, pdf.Length - 6, 6));
        var path = CheckValid("dotnet_report.pdf", pdf);
        Assert.True(PageCount(path) >= 3);
    }

    [Fact]
    public void SaveWritesTheSameBytesAsRender()
    {
        using var doc = new PdfDocument();
        doc.AddText("hello");
        var path = Path.Combine(AppContext.BaseDirectory, "dotnet_save.pdf");
        doc.Save(path);
        var saved = File.ReadAllBytes(path);
        Assert.Equal(doc.Render(), saved);
        CheckValid("dotnet_save_check.pdf", saved);
    }

    [Fact]
    public void EmptyDocumentIsValid()
    {
        using var doc = new PdfDocument();
        var path = CheckValid("dotnet_empty.pdf", doc.Render());
        Assert.Equal(1, PageCount(path));
    }

    [Fact]
    public void ErrorsSurfaceAsPdfExceptionWithNativeMessage()
    {
        using var doc = new PdfDocument();
        var ex = Assert.Throws<PdfException>(() => doc.AddRawImage(2, 2, 3, new byte[5], 50f));
        Assert.Equal(-4, ex.Code);
        Assert.Contains("expected 12 bytes", ex.Message);

        ex = Assert.Throws<PdfException>(() => doc.AddRawImage(2, 2, 4, new byte[16], 50f));
        Assert.Equal(-3, ex.Code);

        ex = Assert.Throws<PdfException>(() => doc.AddText("x", (PdfFont)9));
        Assert.Equal(-3, ex.Code);

        ex = Assert.Throws<PdfException>(() => doc.AddJpeg(new byte[] { 1, 2, 3, 4 }, 50f));
        Assert.Equal(-4, ex.Code);

        // Too many cells for the table is detected at render time.
        using var table = new PdfTable(new[] { 50f });
        table.AddRow("a", "b");
        doc.AddTable(table);
        ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Contains("more cells than columns", ex.Message);
    }

    [Fact]
    public void StringsWithNulAreRejectedNotTruncated()
    {
        using var doc = new PdfDocument();
        Assert.Throws<ArgumentException>(() => doc.AddText("before\0after"));
        using var table = new PdfTable(new[] { 50f });
        Assert.Throws<ArgumentException>(() => table.AddRow("a\0b"));
    }

    [Fact]
    public void ANullRowOrHeaderIsAnArgumentNullException()
    {
        using var table = new PdfTable(new[] { 50f });
        Assert.Throws<ArgumentNullException>(() => table.AddRow(null!));
        Assert.Throws<ArgumentNullException>(() => table.SetHeader(null!));
    }

    [Fact]
    public void InvalidTableArgumentsAreRejected()
    {
        Assert.Throws<PdfException>(() => new PdfTable(Array.Empty<float>()));
        Assert.Throws<PdfException>(() => new PdfTable(new[] { 50f }, -1f));
    }

    [Fact]
    public void DisposedObjectsThrowAndDoubleDisposeIsSafe()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.AddText("x"));
        Assert.Throws<ObjectDisposedException>(() => doc.Render());

        var table = new PdfTable(new[] { 50f });
        table.Dispose();
        table.Dispose();
        Assert.Throws<ObjectDisposedException>(() => table.AddRow("x"));
    }

    [Fact]
    public void ConcurrentDisposeFreesTheHandleOnce()
    {
        for (int round = 0; round < 50; round++)
        {
            var doc = new PdfDocument();
            Parallel.For(0, 8, _ => doc.Dispose());
            Assert.Throws<ObjectDisposedException>(() => doc.Render());
        }
    }

    [Fact]
    public async Task DisposeDuringARenderWaitsForIt()
    {
        // The worker renders in a loop and Dispose starts only after its first render succeeded, so later
        // renders are very likely in flight when Dispose runs; each must return a valid PDF or throw disposed.
        var text = string.Concat(Enumerable.Repeat("lorem ipsum dolor sit amet ", 20000));
        for (int round = 0; round < 5; round++)
        {
            var doc = new PdfDocument().AddText(text);
            var first = new TaskCompletionSource();
            var worker = Task.Run(() =>
            {
                while (true)
                {
                    byte[] pdf;
                    try { pdf = doc.Render(); }
                    catch (ObjectDisposedException) { return; } // the only acceptable way to stop
                    Assert.StartsWith("%PDF-2.0", Encoding.ASCII.GetString(pdf, 0, 8));
                    first.TrySetResult();
                }
            });
            await Task.WhenAny(first.Task, worker);
            Assert.True(first.Task.IsCompleted, "the worker stopped before its first render finished");
            doc.Dispose();
            await worker;
        }
    }

    [Fact]
    public async Task ManyDocumentsOnManyThreads()
    {
        var tasks = Enumerable.Range(0, 8).Select(t => Task.Run(() =>
        {
            for (int i = 0; i < 20; i++)
            {
                using var doc = new PdfDocument();
                doc.AddText($"thread {t} doc {i}");
                var pdf = doc.Render();
                Assert.StartsWith("%PDF-2.0", Encoding.ASCII.GetString(pdf, 0, 8));
            }
        })).ToArray();
        await Task.WhenAll(tasks);
    }

    // Render/AddTable must keep their managed owners alive across the native call;
    // otherwise the finalizer can free the handle while native code is using it.
    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static byte[] RenderUnowned(string text) => new PdfDocument().AddText(text).Render();

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static PdfDocument AddUnownedTable(PdfDocument doc, string[] row)
    {
        var table = new PdfTable(new[] { 100f, 100f, 100f });
        for (int i = 0; i < 200; i++) table.AddRow(row);
        return doc.AddTable(table);
    }

    [Fact]
    public async Task UndisposedObjectsSurviveGcDuringNativeCalls()
    {
        var text = string.Concat(Enumerable.Repeat("lorem ipsum dolor sit amet ", 4000));
        var reference = new PdfDocument().AddText(text).Render();
        var row = new[] { "a", "b", "c" };
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(2.5));
        var gc = Task.Run(() =>
        {
            while (!stop.IsCancellationRequested) { GC.Collect(); GC.WaitForPendingFinalizers(); }
        });
        var workers = Enumerable.Range(0, 4).Select(_ => Task.Run(() =>
        {
            while (!stop.IsCancellationRequested)
            {
                Assert.Equal(reference, RenderUnowned(text));
                using var doc = new PdfDocument();
                AddUnownedTable(doc, row);
            }
        })).ToArray();
        await Task.WhenAll(workers);
        await gc;
    }

    // Custom-font PDFs (Type0) stay out of test-output/: the Arlington check cannot validate them yet.
    private static byte[] FixtureFont()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir != null; dir = dir.Parent)
        {
            var path = Path.Combine(dir.FullName, "ffi", "tests", "fixtures", "pdfgen-test.ttf");
            if (File.Exists(path)) return File.ReadAllBytes(path);
        }
        throw new FileNotFoundException("ffi/tests/fixtures/pdfgen-test.ttf not found above " + AppContext.BaseDirectory);
    }

    private static void CheckValidTemp(byte[] pdf)
    {
        var path = Path.Combine(Path.GetTempPath(), "pdfgen-font-" + Guid.NewGuid().ToString("N") + ".pdf");
        try
        {
            File.WriteAllBytes(path, pdf);
            var (exit, output) = Qpdf("--check", path);
            Assert.True(exit == 0, $"qpdf --check exited {exit}:\n{output}");
            Assert.DoesNotContain("WARNING", output);
        }
        finally { File.Delete(path); }
    }

    [Fact]
    public void CustomFontTextRendersAsType0()
    {
        using var doc = new PdfDocument();
        var font = doc.AddFont(FixtureFont());
        doc.AddText("ABC \u0416\u4E2D\U0001F600", font, 14f);
        var pdf = doc.Render();
        Assert.Contains("/Type0", Encoding.Latin1.GetString(pdf));
        CheckValidTemp(pdf);
    }

    [Fact]
    public void TwoCustomFontsAndBuiltInsShareADocument()
    {
        using var doc = new PdfDocument();
        var bytes = FixtureFont();
        var a = doc.AddFont(bytes);
        var b = doc.AddFont(bytes);
        Assert.NotSame(a, b);
        doc.AddText("A", a).AddText("B", b).AddText("built-in", PdfFont.Courier).AddText("plain");
        CheckValidTemp(doc.Render());
    }

    [Fact]
    public void CustomFontFromAnotherDocumentIsRejected()
    {
        using var one = new PdfDocument();
        using var two = new PdfDocument();
        var font = one.AddFont(FixtureFont());
        var ex = Assert.Throws<ArgumentException>(() => two.AddText("A", font));
        Assert.Equal("font", ex.ParamName);
        one.AddText("A", font);
        Assert.Contains("/Type0", Encoding.Latin1.GetString(one.Render()));
    }

    [Fact]
    public void BadFontBytesGiveTheLibraryError()
    {
        using var doc = new PdfDocument();
        var ex = Assert.Throws<PdfException>(() => doc.AddFont(new byte[] { 1, 2, 3, 4, 5, 6, 7, 8 }));
        Assert.Contains("bad font", ex.Message);
        ex = Assert.Throws<PdfException>(() => doc.AddFont(Array.Empty<byte>()));
        Assert.Contains("bad font", ex.Message);
        Assert.Throws<ArgumentNullException>(() => doc.AddFont(null!));
    }

    [Fact]
    public void CustomFontAfterDisposeThrows()
    {
        var doc = new PdfDocument();
        var font = doc.AddFont(FixtureFont());
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.AddText("A", font));
        Assert.Throws<ObjectDisposedException>(() => doc.AddFont(FixtureFont()));
    }

    [Fact]
    public void LimitsDefaultToTheirCeilings()
    {
        using var doc = new PdfDocument();
        Assert.Equal(10_000, doc.GetLimit(PdfLimit.Pages));
        Assert.Equal(268_435_456, doc.GetLimit(PdfLimit.ContentBytes));
        Assert.Equal(256, doc.GetLimit(PdfLimit.Columns));
        Assert.Equal(64, doc.GetLimit(PdfLimit.Fonts));
        Assert.Equal(16_777_216, doc.GetLimit(PdfLimit.FontFileBytes));
    }

    [Fact]
    public void SetLimitRoundTripsAndTouchesOnlyThatLimit()
    {
        using var doc = new PdfDocument();
        Assert.Same(doc, doc.SetLimit(PdfLimit.Pages, 5));
        doc.SetLimit(PdfLimit.ContentBytes, 1_000_000)
           .SetLimit(PdfLimit.Columns, 8)
           .SetLimit(PdfLimit.Fonts, 0)
           .SetLimit(PdfLimit.FontFileBytes, 1);
        Assert.Equal(5, doc.GetLimit(PdfLimit.Pages));
        Assert.Equal(1_000_000, doc.GetLimit(PdfLimit.ContentBytes));
        Assert.Equal(8, doc.GetLimit(PdfLimit.Columns));
        Assert.Equal(0, doc.GetLimit(PdfLimit.Fonts));
        Assert.Equal(1, doc.GetLimit(PdfLimit.FontFileBytes));

        using var other = new PdfDocument();
        Assert.Equal(10_000, other.GetLimit(PdfLimit.Pages));
    }

    [Fact]
    public void OutOfRangeLimitsAreRejectedAndKeepTheOldValue()
    {
        using var doc = new PdfDocument();
        var ex = Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Pages, 10_001));
        Assert.Equal(-3, ex.Code);
        Assert.False(string.IsNullOrEmpty(ex.Message));
        Assert.Equal(10_000, doc.GetLimit(PdfLimit.Pages));

        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Pages, 0)).Code);
        Assert.Equal(10_000, doc.GetLimit(PdfLimit.Pages));

        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Columns, 257)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Fonts, 65)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.FontFileBytes, 16_777_217)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.ContentBytes, 268_435_457)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Pages, long.MaxValue)).Code);
        Assert.Equal(256, doc.GetLimit(PdfLimit.Columns));
        Assert.Equal(64, doc.GetLimit(PdfLimit.Fonts));
        Assert.Equal(16_777_216, doc.GetLimit(PdfLimit.FontFileBytes));
        Assert.Equal(268_435_456, doc.GetLimit(PdfLimit.ContentBytes));
    }

    [Fact]
    public void NegativeLimitValuesAndUnknownLimitsAreRejected()
    {
        using var doc = new PdfDocument();
        doc.SetLimit(PdfLimit.Pages, 7);
        Assert.Throws<ArgumentOutOfRangeException>(() => doc.SetLimit(PdfLimit.Pages, -1));
        Assert.Throws<ArgumentOutOfRangeException>(() => doc.SetLimit(PdfLimit.Pages, long.MinValue));
        Assert.Equal(7, doc.GetLimit(PdfLimit.Pages));

        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit((PdfLimit)9, 1)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.GetLimit((PdfLimit)9)).Code);
    }

    [Fact]
    public void LoweringPagesFailsRenderOfALongerDocument()
    {
        using var two = new PdfDocument().SetLimit(PdfLimit.Pages, 1);
        two.AddText("one").AddPageBreak().AddText("two");
        var ex = Assert.Throws<PdfException>(() => two.Render());
        Assert.Equal(-4, ex.Code);

        using var one = new PdfDocument().SetLimit(PdfLimit.Pages, 1);
        one.AddText("only page");
        var path = CheckValid("dotnet_limit_pages.pdf", one.Render());
        Assert.Equal(1, PageCount(path));
    }

    [Fact]
    public void LoweringColumnsFailsRenderOfAWiderTable()
    {
        using var doc = new PdfDocument().SetLimit(PdfLimit.Columns, 2);
        using var table = new PdfTable(new[] { 50f, 50f, 50f });
        table.AddRow("a", "b", "c");
        doc.AddTable(table);
        Assert.Equal(-4, Assert.Throws<PdfException>(() => doc.Render()).Code);
    }

    [Fact]
    public void FontLimitsApplyWhenAFontIsAdded()
    {
        var bytes = FixtureFont();

        using var none = new PdfDocument().SetLimit(PdfLimit.Fonts, 0);
        Assert.Equal(-4, Assert.Throws<PdfException>(() => none.AddFont(bytes)).Code);

        using var tiny = new PdfDocument().SetLimit(PdfLimit.FontFileBytes, 1);
        Assert.Equal(-4, Assert.Throws<PdfException>(() => tiny.AddFont(bytes)).Code);

        // Fonts already added must fit the new limit.
        using var doc = new PdfDocument();
        doc.AddFont(bytes);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.Fonts, 0)).Code);
        Assert.Equal(64, doc.GetLimit(PdfLimit.Fonts));
        doc.SetLimit(PdfLimit.Fonts, 1);
        Assert.Equal(-4, Assert.Throws<PdfException>(() => doc.AddFont(bytes)).Code);
    }

    [Fact]
    public void LoweringContentBytesFailsRender()
    {
        using var doc = new PdfDocument().SetLimit(PdfLimit.ContentBytes, 1);
        doc.AddText("some page content");
        var ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Equal(-4, ex.Code);
    }

    [Fact]
    public void ContentBytesBelowHeldFontBytesIsRejectedAndKeepsTheOldValue()
    {
        var bytes = FixtureFont();
        using var doc = new PdfDocument();
        doc.AddFont(bytes);
        var ex = Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.ContentBytes, bytes.Length - 1));
        Assert.Equal(-3, ex.Code);
        Assert.Equal(268_435_456, doc.GetLimit(PdfLimit.ContentBytes));
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetLimit(PdfLimit.FontFileBytes, bytes.Length - 1)).Code);
        Assert.Equal(16_777_216, doc.GetLimit(PdfLimit.FontFileBytes));
        doc.SetLimit(PdfLimit.ContentBytes, bytes.Length);
        Assert.Equal(bytes.Length, doc.GetLimit(PdfLimit.ContentBytes));
    }

    [Fact]
    public void LimitsOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.SetLimit(PdfLimit.Pages, 1));
        Assert.Throws<ObjectDisposedException>(() => doc.GetLimit(PdfLimit.Pages));
    }

    private static string PdfText(byte[] pdf) => Encoding.UTF8.GetString(pdf);

    [Fact]
    public void EveryFieldAndBothDatesAreWrittenToTheXmpInfoAndCatalog()
    {
        using var doc = new PdfDocument();
        doc.AddText("body");
        Assert.Same(doc, doc.SetMetadata(PdfMetadataField.Title, "Quarterly Report"));
        doc.SetMetadata(PdfMetadataField.Author, "Ann Author")
           .SetMetadata(PdfMetadataField.Subject, "Numbers")
           .SetMetadata(PdfMetadataField.Keywords, "q3, finance")
           .SetMetadata(PdfMetadataField.Creator, "report-tool")
           .SetMetadata(PdfMetadataField.Producer, "pdfgen " + PdfDocument.NativeVersion)
           .SetMetadata(PdfMetadataField.Language, "en-GB");
        Assert.Same(doc, doc.SetCreated(new DateTimeOffset(2026, 11, 29, 14, 45, 26, TimeSpan.FromHours(8))));
        Assert.Same(doc, doc.SetModified(new DateTimeOffset(2026, 11, 30, 1, 2, 3, TimeSpan.Zero)));

        var pdf = doc.Render();
        CheckValid("dotnet_metadata_all.pdf", pdf);
        var text = PdfText(pdf);
        Assert.Contains("<?xpacket begin=", text);
        Assert.Contains("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Quarterly Report</rdf:li></rdf:Alt></dc:title>", text);
        Assert.Contains("<dc:creator><rdf:Seq><rdf:li>Ann Author</rdf:li></rdf:Seq></dc:creator>", text);
        Assert.Contains("<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Numbers</rdf:li></rdf:Alt></dc:description>", text);
        Assert.Contains("<pdf:Keywords>q3, finance</pdf:Keywords>", text);
        Assert.Contains("<xmp:CreatorTool>report-tool</xmp:CreatorTool>", text);
        Assert.Contains("<pdf:Producer>pdfgen " + PdfDocument.NativeVersion + "</pdf:Producer>", text);
        Assert.Contains("<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>", text);
        Assert.Contains("<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>", text);
        Assert.Contains("<xmp:ModifyDate>2026-11-30T01:02:03Z</xmp:ModifyDate>", text);
        Assert.Contains("/CreationDate (D:20261129144526+08'00)", text);
        Assert.Contains("/ModDate (D:20261130010203Z)", text);
        Assert.Contains("/Lang (en-GB)", text);
        Assert.Contains("/Info ", text);
        Assert.Contains("/Type /Metadata /Subtype /XML", text);
    }

    [Fact]
    public void NullAndEmptyClearFieldsAndTheMetadataObjectsDisappear()
    {
        using var plain = new PdfDocument().AddText("body");
        var reference = plain.Render();
        Assert.DoesNotContain("/Metadata", PdfText(reference));

        using var doc = new PdfDocument().AddText("body");
        doc.SetMetadata(PdfMetadataField.Title, "T")
           .SetMetadata(PdfMetadataField.Author, "A")
           .SetMetadata(PdfMetadataField.Language, "de")
           .SetCreated(new DateTimeOffset(2026, 1, 2, 3, 4, 5, TimeSpan.Zero))
           .SetModified(new DateTimeOffset(2026, 1, 2, 3, 4, 6, TimeSpan.Zero));

        // Clearing one field leaves the rest.
        doc.SetMetadata(PdfMetadataField.Title, null);
        var partial = PdfText(doc.Render());
        Assert.DoesNotContain("dc:title", partial);
        Assert.Contains("<dc:creator>", partial);
        Assert.Contains("/Lang (de)", partial);

        // Null clears text fields, an empty string clears them too, and null clears typed dates.
        doc.SetMetadata(PdfMetadataField.Author, "")
           .SetMetadata(PdfMetadataField.Language, null)
           .SetCreated(null);
        var datesOnly = PdfText(doc.Render());
        Assert.DoesNotContain("dc:creator", datesOnly);
        Assert.DoesNotContain("/Lang", datesOnly);
        Assert.DoesNotContain("/CreationDate", datesOnly);
        Assert.DoesNotContain("xmp:CreateDate", datesOnly);
        Assert.Contains("/ModDate (D:20260102030406Z)", datesOnly);

        doc.SetMetadata(PdfMetadataField.Modified, "");
        var cleared = doc.Render();
        var clearedText = PdfText(cleared);
        Assert.DoesNotContain("/Metadata", clearedText);
        Assert.DoesNotContain("<?xpacket", clearedText);
        Assert.DoesNotContain("/Info", clearedText);
        Assert.DoesNotContain("/Lang", clearedText);
        Assert.Equal(reference, cleared);
        CheckValid("dotnet_metadata_cleared.pdf", cleared);
    }

    [Fact]
    public void RejectedValuesThrowTheNativeErrorAndKeepTheOldValue()
    {
        using var doc = new PdfDocument().AddText("body");
        doc.SetMetadata(PdfMetadataField.Title, "Old title")
           .SetMetadata(PdfMetadataField.Language, "en")
           .SetMetadata(PdfMetadataField.Created, "2026-11-29T14:45:26Z");

        var ex = Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Title, "bad\u0001title"));
        Assert.Equal(-3, ex.Code);
        Assert.False(string.IsNullOrEmpty(ex.Message));
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Language, "en_GB")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Created, "2026-13-45T00:00:00Z")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Created, "2026-11-29T14:45:26.5Z")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Modified, "yesterday")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata((PdfMetadataField)99, "x")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetMetadata((PdfMetadataField)(-1), "x")).Code);

        var text = PdfText(doc.Render());
        Assert.Contains(">Old title<", text);
        Assert.DoesNotContain("bad", text);
        Assert.Contains("/Lang (en)", text);
        Assert.Contains("/CreationDate (D:20261129144526Z)", text);
        Assert.DoesNotContain("/ModDate", text);
    }

    [Fact]
    public void TextFieldsAreLimitedTo64KiB()
    {
        using var doc = new PdfDocument().AddText("body");
        doc.SetMetadata(PdfMetadataField.Subject, new string('a', 65_536));
        var ex = Assert.Throws<PdfException>(() => doc.SetMetadata(PdfMetadataField.Subject, new string('a', 65_537)));
        Assert.Equal(-3, ex.Code);
        Assert.Contains(new string('a', 65_536), PdfText(doc.Render()));
    }

    [Fact]
    public void TypedDatesKeepTheirOffsetWriteZAndTruncateFractionalSeconds()
    {
        using var doc = new PdfDocument().AddText("body");
        doc.SetCreated(new DateTimeOffset(2026, 1, 2, 3, 4, 5, 999, TimeSpan.FromMinutes(-210)))
           .SetModified(new DateTimeOffset(2026, 1, 2, 3, 4, 5, 999, TimeSpan.Zero));
        var pdf = doc.Render();
        var text = PdfText(pdf);
        Assert.Contains("<xmp:CreateDate>2026-01-02T03:04:05-03:30</xmp:CreateDate>", text);
        Assert.Contains("/CreationDate (D:20260102030405-03'30)", text);
        Assert.Contains("<xmp:ModifyDate>2026-01-02T03:04:05Z</xmp:ModifyDate>", text);
        Assert.Contains("<xmp:MetadataDate>2026-01-02T03:04:05Z</xmp:MetadataDate>", text);
        Assert.Contains("/ModDate (D:20260102030405Z)", text);
        CheckValid("dotnet_metadata_dates.pdf", pdf);

        doc.SetCreated(new DateTimeOffset(2026, 6, 7, 8, 9, 10, TimeSpan.FromHours(14)))
           .SetModified(new DateTimeOffset(9999, 12, 31, 23, 59, 59, TimeSpan.FromHours(12)));
        text = PdfText(doc.Render());
        Assert.Contains("/CreationDate (D:20260607080910+14'00)", text);
        Assert.Contains("/ModDate (D:99991231235959+12'00)", text);

        doc.SetCreated(new DateTimeOffset(1, 1, 1, 0, 0, 0, TimeSpan.Zero));
        Assert.Contains("/CreationDate (D:00010101000000Z)", PdfText(doc.Render()));

        // The string form takes the same ISO 8601 text.
        doc.SetMetadata(PdfMetadataField.Created, "2026-11-29T14:45:26+08:00");
        Assert.Contains("/CreationDate (D:20261129144526+08'00)", PdfText(doc.Render()));
    }

    [Fact]
    public void NonLatinAndXmlSpecialCharactersRoundTripThroughTheXmp()
    {
        using var doc = new PdfDocument().AddText("body");
        const string title = "\u041E\u0442\u0447\u0451\u0442 \u62A5\u544A \U0001F600";
        doc.SetMetadata(PdfMetadataField.Title, title)
           .SetMetadata(PdfMetadataField.Author, "Tom & Jerry <tj@example.org>")
           .SetMetadata(PdfMetadataField.Keywords, "a\tb\nc");
        var pdf = doc.Render();
        CheckValid("dotnet_metadata_unicode.pdf", pdf);

        // The packet is uncompressed UTF-8: the raw bytes of the title are in the file.
        Assert.True(pdf.AsSpan().IndexOf(Encoding.UTF8.GetBytes(">" + title + "<")) >= 0);
        var text = PdfText(pdf);
        Assert.Contains("Tom &amp; Jerry &lt;tj@example.org&gt;", text);
        Assert.DoesNotContain("<tj@example.org>", text);
    }

    [Fact]
    public void MetadataStringsWithNulAreRejectedNotTruncated()
    {
        using var doc = new PdfDocument();
        Assert.Throws<ArgumentException>(() => doc.SetMetadata(PdfMetadataField.Title, "before\0after"));
        Assert.DoesNotContain("/Metadata", PdfText(doc.Render()));
    }

    [Fact]
    public void MetadataOnADisposedDocumentThrows()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.SetMetadata(PdfMetadataField.Title, "x"));
        Assert.Throws<ObjectDisposedException>(() => doc.SetMetadata(PdfMetadataField.Title, null));
        Assert.Throws<ObjectDisposedException>(() => doc.SetCreated(DateTimeOffset.UnixEpoch));
        Assert.Throws<ObjectDisposedException>(() => doc.SetModified(null));
    }

    private static string QdfText(string pdfPath)
    {
        var qdf = Path.ChangeExtension(pdfPath, ".qdf");
        var (exit, output) = Qpdf("--qdf", "--object-streams=disable", pdfPath, qdf);
        Assert.True(exit == 0, $"qpdf --qdf exited {exit}:\n{output}");
        return File.ReadAllText(qdf, Encoding.Latin1);
    }

    [Fact]
    public void HeaderAndFooterTextBandStyleAndNumberingRenderAndValidate()
    {
        using var doc = new PdfDocument();
        doc.AddText("page one").AddPageBreak().AddText("page two").AddPageBreak().AddText("page three");
        Assert.Same(doc, doc.SetPageText(PdfPageSlot.HeaderLeft, "Quarterly Report"));
        doc.SetPageText(PdfPageSlot.FooterCenter, "Page {page} of {pages}")
           .SetPageText(PdfPageSlot.FooterRight, "{{literal}}");
        Assert.Same(doc, doc.SetPageBandStyle(PdfBand.Footer, PdfFont.Courier, 8f));
        doc.SetPageBandStyle(PdfBand.Header, PdfFont.HelveticaBold, 10f);
        Assert.Same(doc, doc.SetPageNumbering(5, true));

        var pdf = doc.Render();
        var path = CheckValid("dotnet_header_footer.pdf", pdf);
        Assert.Equal(3, PageCount(path));
        var text = QdfText(path);
        Assert.Contains("(Page 6 of 7)", text);
        Assert.Contains("(Page 7 of 7)", text);
        Assert.DoesNotContain("(Page 5 of 7)", text);
        Assert.Equal(2, text.Split("(Quarterly Report)").Length - 1);
        Assert.Contains("({literal})", text);
        Assert.Equal(pdf, doc.Render());
    }

    [Fact]
    public void NullAndEmptyClearPageTextAndDefaultsRenderAsBefore()
    {
        using var reference = new PdfDocument();
        reference.AddText("body");
        using var doc = new PdfDocument();
        doc.AddText("body");
        doc.SetPageText(PdfPageSlot.HeaderCenter, "x").SetPageText(PdfPageSlot.FooterLeft, "y");
        doc.SetPageText(PdfPageSlot.HeaderCenter, null).SetPageText(PdfPageSlot.FooterLeft, "");
        Assert.Equal(reference.Render(), doc.Render());
    }

    [Fact]
    public void RejectedPageSettingsThrowWithTheAbiCodeAndKeepOldValues()
    {
        using var doc = new PdfDocument();
        doc.AddText("body").SetPageText(PdfPageSlot.FooterLeft, "keep");
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageText((PdfPageSlot)6, "x")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageText((PdfPageSlot)(-1), "x")).Code);
        var bad = Assert.Throws<PdfException>(() => doc.SetPageText(PdfPageSlot.FooterLeft, "{bad}"));
        Assert.Equal(-3, bad.Code);
        Assert.NotEmpty(bad.Message);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageText(PdfPageSlot.FooterLeft, "a\u0001b")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle(PdfBand.Footer, PdfFont.Helvetica, 0f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle(PdfBand.Footer, PdfFont.Helvetica, 20.5f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle(PdfBand.Footer, PdfFont.Helvetica, float.NaN)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle((PdfBand)2, PdfFont.Helvetica, 9f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageBandStyle(PdfBand.Header, (PdfFont)77, 9f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPageNumbering(1_000_001, false)).Code);
        Assert.Throws<ArgumentException>(() => doc.SetPageText(PdfPageSlot.FooterLeft, "a\0b"));
        doc.SetPageNumbering(1_000_000, false);
        CheckValid("dotnet_header_footer_keep.pdf", doc.Render());
    }

    [Fact]
    public void LinksAnchorsAndBookmarksRender()
    {
        using var doc = new PdfDocument();
        Assert.Same(doc, doc.AddAnchor("top"));
        Assert.Same(doc, doc.AddBookmark("Chapter One", 1));
        doc.AddText("Visit the site");
        Assert.Same(doc, doc.LinkLastToUri("https://example.org/a"));
        doc.AddBookmark("Section", 2).AddPageBreak().AddAnchor("end").AddText("Back to top");
        Assert.Same(doc, doc.LinkLastToAnchor("top"));
        doc.AddText("Jump to end");
        doc.LinkLastToAnchor("end");

        var pdf = doc.Render();
        CheckValid("dotnet_links_bookmarks.pdf", pdf);
        var text = PdfText(pdf);
        Assert.Contains("/Subtype /Link", text);
        Assert.Contains("https://example.org/a", text);
        Assert.Contains("/Title (Chapter One)", text);
        Assert.Contains("/Outlines", text);
        Assert.Equal(pdf, doc.Render());
    }

    [Fact]
    public void RejectedLinksAndBookmarksThrowAtTheCallOrAtRender()
    {
        using var doc = new PdfDocument();
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.LinkLastToUri("https://example.org")).Code);
        doc.AddText("body");
        var js = Assert.Throws<PdfException>(() => doc.LinkLastToUri("javascript:alert(1)"));
        Assert.Equal(-3, js.Code);
        Assert.NotEmpty(js.Message);
        doc.LinkLastToUri("http://example.org");
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.LinkLastToUri("http://example.org/2")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddBookmark("t", 0)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddBookmark("t", 9)).Code);
        Assert.Throws<ArgumentNullException>(() => doc.AddAnchor(null!));
        Assert.Throws<ArgumentNullException>(() => doc.AddBookmark(null!, 1));
        Assert.Throws<ArgumentNullException>(() => doc.LinkLastToUri(null!));
        Assert.Throws<ArgumentNullException>(() => doc.LinkLastToAnchor(null!));
        Assert.Throws<ArgumentException>(() => doc.AddAnchor("a\0b"));
        doc.Render();

        using var missing = new PdfDocument();
        missing.AddText("x").LinkLastToAnchor("nowhere");
        Assert.Equal(-4, Assert.Throws<PdfException>(() => missing.Render()).Code);

        using var level2 = new PdfDocument();
        level2.AddBookmark("Deep", 2).AddText("x");
        Assert.Equal(-4, Assert.Throws<PdfException>(() => level2.Render()).Code);
    }

    [Fact]
    public void DocumentWithoutLinksRendersAsBefore()
    {
        using var doc = new PdfDocument();
        doc.AddText("plain").AddPageBreak().AddText("text");
        var before = doc.Render();
        Assert.Throws<PdfException>(() => doc.LinkLastToUri("javascript:alert(1)"));
        Assert.Throws<PdfException>(() => doc.AddBookmark("t", 0));
        Assert.Throws<PdfException>(() => doc.AddBookmark("t", 9));
        var after = doc.Render();
        Assert.Equal(before, after);
        var text = PdfText(after);
        Assert.DoesNotContain("/Outlines", text);
        Assert.DoesNotContain("/Annots", text);
        Assert.DoesNotContain("/Subtype /Link", text);
    }

    [Fact]
    public void LinksAndBookmarksOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.AddAnchor("a"));
        Assert.Throws<ObjectDisposedException>(() => doc.AddBookmark("t", 1));
        Assert.Throws<ObjectDisposedException>(() => doc.LinkLastToUri("https://example.org"));
        Assert.Throws<ObjectDisposedException>(() => doc.LinkLastToAnchor("a"));
    }

    [Fact]
    public void BandStyleRejectsAFontFromAnotherDocument()
    {
        using var a = new PdfDocument();
        using var b = new PdfDocument();
        var font = b.AddFont(FixtureFont());
        Assert.Throws<ArgumentException>(() => a.SetPageBandStyle(PdfBand.Header, font, 9f));
        Assert.Throws<ArgumentNullException>(() => a.SetPageBandStyle(PdfBand.Header, (PdfCustomFont)null!, 9f));
    }

    [Fact]
    public void PageSettingsOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.SetPageText(PdfPageSlot.HeaderLeft, "x"));
        Assert.Throws<ObjectDisposedException>(() => doc.SetPageBandStyle(PdfBand.Header, PdfFont.Courier, 9f));
        Assert.Throws<ObjectDisposedException>(() => doc.SetPageNumbering(1, false));
    }
}
