using System.Diagnostics;
using System.Text;
using PdfGen;
using Xunit;

namespace PdfGen.Tests;

public partial class PdfTests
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

    // 4x2 RGBA, alpha 40, 100, 160, 220 across each row.
    private static readonly byte[] RgbaPng = Convert.FromHexString(
        "89504e470d0a1a0a0000000d49484452000000040000000208060000007fa87d630000002749444154789c63606038a161c37022a582e1c4822d0c27ee3030a4000552800229408194137700d5920eb1363860360000000049454e44ae426082");

    [Fact]
    public void PngWithAlphaBecomesAnImageWithASoftMask()
    {
        using var doc = new PdfDocument();
        doc.AddPng(RgbaPng, 64f);
        var path = CheckValid("dotnet_png.pdf", doc.Render());
        var text = Encoding.Latin1.GetString(File.ReadAllBytes(path));
        Assert.Contains("/Width 4 /Height 2", text);
        Assert.Contains("/SMask", text);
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

        ex = Assert.Throws<PdfException>(() => doc.AddText("x", (PdfFont)99));
        Assert.Equal(-3, ex.Code);

        ex = Assert.Throws<PdfException>(() => doc.AddJpeg(new byte[] { 1, 2, 3, 4 }, 50f));
        Assert.Equal(-4, ex.Code);

        ex = Assert.Throws<PdfException>(() => doc.AddPng(new byte[] { 1, 2, 3, 4 }, 50f));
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

    private const string Svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 50\">" +
        "<rect x=\"10\" y=\"5\" width=\"30\" height=\"20\" fill=\"#f00\" fill-opacity=\"0.5\"/>" +
        "<path d=\"M0 0 L100 50\" stroke=\"blue\"/><text x=\"5\" y=\"45\" font-size=\"8\">Hi</text></svg>";

    [Fact]
    public void SvgIsDrawnAsVectorOperatorsNotAnImage()
    {
        using var doc = new PdfDocument();
        Assert.Same(doc, doc.AddSvg(Svg, 200f));
        var path = CheckValid("dotnet_svg.pdf", doc.Render());
        var text = QdfText(path);
        // A 100 x 50 viewBox at 200 pt is 200 x 100 pt, clipped at the top margin (y 792 - 100).
        Assert.Contains("50 692 200 100 re W n", text);
        Assert.Contains("2 0 0 -2 50 792 cm", text);
        Assert.Contains("1 0 0 rg", text);
        Assert.Contains("0 0 1 RG", text);
        Assert.Contains("0 0 m\n100 50 l\nB", text.Replace("\r\n", "\n")); // an open path is filled as well as stroked
        Assert.Contains("(Hi) Tj", text);
        Assert.Contains("/Type /ExtGState", text);
        Assert.DoesNotContain("/Subtype /Image", text);
        Assert.Equal(1, PageCount(path));
    }

    [Fact]
    public void SvgStringAndBytesGiveTheSameDocument()
    {
        using var a = new PdfDocument();
        a.AddSvg(Svg, 120f);
        using var b = new PdfDocument();
        b.AddSvg(Encoding.UTF8.GetBytes(Svg), 120f);
        Assert.Equal(a.Render(), b.Render());
        Assert.Equal(a.Render(), a.Render());
    }

    [Fact]
    public void SvgStringIsSentAsUtf8()
    {
        using var doc = new PdfDocument();
        doc.AddSvg("<svg viewBox=\"0 0 100 20\"><text x=\"1\" y=\"15\" font-size=\"10\">caf\u00e9 \u4e2d</text></svg>", 100f);
        var text = QdfText(CheckValid("dotnet_svg_utf8.pdf", doc.Render()));
        // The WinAnsi byte E9 (qdf is read as Latin-1) and `?` for a character outside WinAnsi.
        Assert.Contains("(caf\u00e9 ?) Tj", text);
    }

    [Fact]
    public void RejectedSvgThrowsWithTheLineAndFeatureAndChangesNothing()
    {
        using var doc = new PdfDocument();
        doc.AddText("kept", PdfFont.Helvetica, 12f);
        var before = doc.Render();

        var ex = Assert.Throws<PdfException>(() => doc.AddSvg("<svg viewBox=\"0 0 10 10\">\n<pattern id=\"g\"/></svg>", 100f));
        Assert.Equal(-4, ex.Code);
        Assert.Contains("line 2", ex.Message);
        Assert.Contains("pattern", ex.Message);
        ex = Assert.Throws<PdfException>(() => doc.AddSvg("<svg viewBox=\"0 0 10 10\"><rect width=\"1\" height=\"1\" fill=\"url(x.svg#g)\"/></svg>", 100f));
        Assert.Contains("paint server", ex.Message);
        ex = Assert.Throws<PdfException>(() => doc.AddSvg("<!DOCTYPE svg [<!ENTITY x \"y\">]><svg viewBox=\"0 0 1 1\"/>", 100f));
        Assert.Contains("DOCTYPE", ex.Message);
        ex = Assert.Throws<PdfException>(() => doc.AddSvg(new byte[] { 0x3c, 0x73, 0xff }, 100f));
        Assert.Contains("UTF-8", ex.Message);
        ex = Assert.Throws<PdfException>(() => doc.AddSvg(new byte[(8 << 20) + 1], 100f));
        Assert.Equal(-4, ex.Code);
        Assert.Contains("bytes", ex.Message);
        Assert.Equal(before, doc.Render());
    }

    [Fact]
    public void SvgBadWidthAndBadArgumentsThrow()
    {
        using var doc = new PdfDocument();
        foreach (var w in new[] { 0f, -1f, float.NaN, float.PositiveInfinity })
        {
            var ex = Assert.Throws<PdfException>(() => doc.AddSvg(Svg, w));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("svg width", ex.Message);
        }
        Assert.Throws<ArgumentNullException>(() => doc.AddSvg((string)null!, 100f));
        Assert.Throws<ArgumentNullException>(() => doc.AddSvg((byte[])null!, 100f));
        Assert.Throws<ArgumentException>(() => doc.AddSvg("<svg viewBox=\"0 0 1 1\">\ud800</svg>", 100f));
    }

    [Fact]
    public void SvgBlocksCanBeLinkedAndNamedAndFlowLikeImages()
    {
        using var doc = new PdfDocument();
        doc.AddBookmark("Figure", 1).AddAnchor("fig").AddSvg(Svg, 100f).LinkLastToUri("https://example.com/f");
        doc.AddText("see the figure").LinkLastToAnchor("fig");
        var text = QdfText(CheckValid("dotnet_svg_links.pdf", doc.Render()));
        Assert.Equal(2, text.Split("/Subtype /Link").Length - 1);
        Assert.Contains("/URI (https://example.com/f)", text);
        Assert.Contains("/Outlines", text);

        // 300 pt high and 8 pt apart: two to a page.
        using var flow = new PdfDocument();
        for (int i = 0; i < 5; i++) flow.AddSvg("<svg viewBox=\"0 0 400 300\"/>", 400f);
        Assert.Equal(3, PageCount(CheckValid("dotnet_svg_flow.pdf", flow.Render())));
    }

    [Fact]
    public void SvgOnADisposedDocumentThrows()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.AddSvg(Svg, 100f));
        Assert.Throws<ObjectDisposedException>(() => doc.AddSvg(Encoding.UTF8.GetBytes(Svg), 100f));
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
        Assert.Throws<ObjectDisposedException>(() => doc.SetPage(612f, 792f, 36f, 50f, 50f, 72f));
    }

    [Fact]
    public void SetPageWritesTheMediaBoxAndPlacesTextInsideTheMargins()
    {
        using var doc = new PdfDocument();
        Assert.Same(doc, doc.SetPage(612f, 792f, 36f, 50f, 50f, 72f));
        doc.AddText("body", PdfFont.Helvetica, 12f);
        var pdf = doc.Render();
        var path = CheckValid("dotnet_set_page.pdf", pdf);
        // qpdf --qdf rewrites the MediaBox array, so check the raw bytes for it.
        var raw = Encoding.Latin1.GetString(pdf);
        Assert.Contains("/MediaBox [0 0 612 792]", raw);
        Assert.DoesNotContain("/MediaBox [0 0 595 842]", raw);
        var text = QdfText(path);
        Assert.Contains("72.00 744.00 Td", text);
    }

    [Fact]
    public void RejectedPageThrowsAndKeepsThePreviousPage()
    {
        using var doc = new PdfDocument();
        doc.SetPage(612f, 792f, 36f, 50f, 50f, 72f).AddText("body", PdfFont.Helvetica, 12f);
        var before = doc.Render();
        var bad = Assert.Throws<PdfException>(() => doc.SetPage(71f, 792f, 36f, 50f, 50f, 72f));
        Assert.Equal(-3, bad.Code);
        Assert.Contains("bad dimension", bad.Message);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(612f, 14401f, 36f, 50f, 50f, 72f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(float.NaN, 792f, 36f, 50f, 50f, 72f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(612f, 792f, -1f, 50f, 50f, 72f)).Code);
        // The text area would be 35 pt wide, then 35 pt tall.
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(612f, 792f, 36f, 300f, 50f, 277f)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.SetPage(612f, 792f, 400f, 50f, 357f, 72f)).Code);
        Assert.Equal(before, doc.Render());
    }

    [Fact]
    public void SetPageToTheDefaultsRendersTheSameBytesAsNeverSettingIt()
    {
        using var plain = new PdfDocument();
        plain.AddText("body", PdfFont.Helvetica, 12f);
        using var explicitDefaults = new PdfDocument();
        explicitDefaults.SetPage(595f, 842f, 50f, 50f, 50f, 50f).AddText("body", PdfFont.Helvetica, 12f);
        Assert.Equal(plain.Render(), explicitDefaults.Render());
    }

    [Fact]
    public void SetPageUsesEachMarginForTheImagePlacement()
    {
        using var doc = new PdfDocument();
        doc.SetPage(612f, 792f, 36f, 40f, 60f, 72f).AddRawImage(1, 1, 1, new byte[] { 0 }, 10000f);
        var text = QdfText(CheckValid("dotnet_set_page_image.pdf", doc.Render()));
        // Text width 612 - 40 - 72 = 500 (the image is capped to it); y = 792 - 36 - 500.
        Assert.Contains("500.00 0 0 500.00 72.00 256.00 cm", text);
    }

    private static PdfDocument BuildStressDoc(int worker, int iter)
    {
        var doc = new PdfDocument();
        var tag = $"w{worker}-i{iter}";
        doc.SetMetadata(PdfMetadataField.Title, $"Stress {tag}")
           .SetMetadata(PdfMetadataField.Author, $"Worker {worker}")
           .SetCreated(new DateTimeOffset(2026, 1, 2, 3, 4, 5, TimeSpan.Zero))
           .SetModified(new DateTimeOffset(2026, 1, 2, 3, 4, 6, TimeSpan.Zero))
           .SetPageText(PdfPageSlot.HeaderLeft, $"header {tag}")
           .SetPageText(PdfPageSlot.FooterCenter, $"footer {tag}")
           .AddBookmark($"Section {tag}", 1)
           .AddAnchor($"a{worker}-{iter}")
           .AddText($"Title {tag}", PdfFont.HelveticaBold, 14f + worker)
           .LinkLastToUri($"https://example.com/{worker}/{iter}");
        for (int k = 0; k < 3 + iter % 4; k++)
            doc.AddText($"Paragraph {k} of {tag}: " + string.Concat(Enumerable.Repeat("lorem ipsum ", 10 + worker)),
                k % 2 == 0 ? PdfFont.Courier : PdfFont.Helvetica, 10f);
        using (var table = new PdfTable(new[] { 80f, 120f, 80f }, 10f))
        {
            table.SetHeader("ID", "Name", "Amount");
            for (int r = 0; r < 5 + iter % 5; r++)
                table.AddRow($"{worker}.{iter}.{r}", $"row {r} {tag}", $"{(worker + 1) * (iter + 1) * (r + 1)}.00");
            doc.AddTable(table);
        }
        var px = new byte[8 * 8 * 3];
        for (int i = 0; i < px.Length; i++) px[i] = (byte)(i * 3 + worker * 7 + iter);
        doc.AddRawImage(8, 8, 3, px, 60f)
           .AddPageBreak()
           .AddText($"last page {tag}", PdfFont.CourierBold, 12f);
        return doc;
    }

    [Fact]
    public void ConcurrentStressIsDeterministicIsolatedAndValid()
    {
        const int Workers = 8, Iters = 25;
        var expected = new byte[Workers, Iters][];
        for (int w = 0; w < Workers; w++)
            for (int i = 0; i < Iters; i++)
            {
                using var d = BuildStressDoc(w, i);
                expected[w, i] = d.Render();
            }

        var actual = new byte[Workers, Iters][];
        var failures = new System.Collections.Concurrent.ConcurrentQueue<string>();
        using var start = new ManualResetEventSlim(false);
        var threads = Enumerable.Range(0, Workers).Select(w => new Thread(() =>
        {
            try
            {
                start.Wait();
                for (int i = 0; i < Iters; i++)
                {
                    var doc = BuildStressDoc(w, i);
                    actual[w, i] = doc.Render();

                    // Deliberate errors; each must carry this worker's own message.
                    var token = $"tok-w{w}-i{i}";
                    var ex = Assert.Throws<PdfException>(() =>
                    {
                        using var bad = new PdfDocument();
                        bad.AddText("x").LinkLastToAnchor(token);
                        bad.Render();
                    });
                    Assert.Equal(-4, ex.Code);
                    Assert.Contains(token, ex.Message);

                    ex = Assert.Throws<PdfException>(() => doc.AddBookmark("t", 100 + w));
                    Assert.Equal(-3, ex.Code);
                    Assert.False(string.IsNullOrEmpty(ex.Message));

                    // Dispose while other workers are rendering.
                    doc.Dispose();
                    Assert.Throws<ObjectDisposedException>(() => doc.Render());
                }
            }
            catch (Exception e) { failures.Enqueue($"worker {w}: {e}"); }
        })).ToList();
        threads.ForEach(t => t.Start());
        start.Set();
        threads.ForEach(t => t.Join());

        Assert.True(failures.IsEmpty, string.Join("\n", failures));
        for (int w = 0; w < Workers; w++)
            for (int i = 0; i < Iters; i++)
                Assert.True(expected[w, i].AsSpan().SequenceEqual(actual[w, i]), $"w{w} i{i} differs");

        for (int w = 0; w < Workers; w++)
        {
            var path = Path.Combine(AppContext.BaseDirectory, $"dotnet_stress_{w}.pdf");
            File.WriteAllBytes(path, actual[w, w * 3 % Iters]);
            var (exit, output) = Qpdf("--check", path);
            File.Delete(path);
            Assert.True(exit == 0, $"qpdf --check exited {exit}:\n{output}");
        }
    }

    // PDF/A files are written to <repo>/dotnet/pdfa-output/ for veraPDF (CI validates that directory). They stay out
    // of test-output/-style Arlington checks: the vendored models have no output intent and no CID fonts.
    private static string PdfaOutput(string name)
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir != null; dir = dir.Parent)
        {
            if (!File.Exists(Path.Combine(dir.FullName, "ffi", "tests", "fixtures", "pdfgen-test.ttf"))) continue;
            var outDir = Path.Combine(dir.FullName, "dotnet", "pdfa-output");
            Directory.CreateDirectory(outDir);
            return Path.Combine(outDir, name);
        }
        throw new FileNotFoundException("repository root not found above " + AppContext.BaseDirectory);
    }

    private static PdfDocument PdfaDocument(out PdfCustomFont font)
    {
        var doc = new PdfDocument();
        doc.SetPdfa(PdfaLevel.A4).SetMetadata(PdfMetadataField.Language, "en-GB")
           .SetMetadata(PdfMetadataField.Title, "PDF/A from .NET")
           .SetMetadata(PdfMetadataField.Created, "2026-11-29T14:45:26+08:00");
        font = doc.AddFont(FixtureFont());
        return doc;
    }

    [Fact]
    public void PdfaDocumentHasXmpOutputIntentAndNoBuiltInFonts()
    {
        using var doc = PdfaDocument(out var font);
        doc.AddText("ABC DEA BCD", font, 14f);
        using (var table = new PdfTable(new[] { 100f, 100f }, 10f))
        {
            table.SetHeader("AB", "CD");
            table.AddRow("A", "B");
            Assert.Same(doc, doc.AddTable(table, font));
        }
        doc.AddSvg("<svg viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\" fill-opacity=\"0.5\"/></svg>", 50f);
        doc.SetPageText(PdfPageSlot.FooterCenter, "ABC");
        doc.SetPageBandStyle(PdfBand.Footer, font, 9f);
        var pdf = doc.Render();
        var text = Encoding.Latin1.GetString(pdf);
        Assert.Contains("<pdfaid:part>4</pdfaid:part>", text);
        Assert.Contains("<pdfaid:rev>2020</pdfaid:rev>", text);
        Assert.Contains("/OutputIntents", text);
        Assert.Contains("/Lang (en-GB)", text);
        Assert.DoesNotContain("/BaseFont /Helvetica", text);
        Assert.DoesNotContain("/CreationDate", text);
        var path = PdfaOutput("dotnet_pdfa.pdf");
        File.WriteAllBytes(path, pdf);
        var (exit, output) = Qpdf("--check", path);
        Assert.True(exit == 0, $"qpdf --check exited {exit}:\n{output}");
        Assert.Equal(pdf, doc.Render());
    }

    [Fact]
    public void PdfaRefusesABuiltInFaceNamingTheBlock()
    {
        using var doc = PdfaDocument(out var font);
        doc.AddText("ABC", font, 12f).AddText("built-in", PdfFont.Courier, 12f);
        var ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("block 1 (text)", ex.Message);

        using var plainTable = new PdfTable(new[] { 100f }, 10f);
        plainTable.AddRow("A");
        using var doc2 = PdfaDocument(out _);
        doc2.AddTable(plainTable);
        ex = Assert.Throws<PdfException>(() => doc2.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("block 0 (table)", ex.Message);

        // Without PDF/A the same text renders, and turning it back off lifts the refusal.
        doc.SetPdfa(PdfaLevel.Off);
        var plain = Encoding.Latin1.GetString(doc.Render());
        Assert.DoesNotContain("pdfaid", plain);
        Assert.DoesNotContain("/OutputIntents", plain);
    }

    [Fact]
    public void PdfaLevelsOtherThanOffAndA4AreRejectedAndKeepTheOldLevel()
    {
        using var doc = PdfaDocument(out var font);
        doc.AddText("ABC", font, 12f);
        foreach (var bad in new[] { 2, -1, 3, 5 })
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetPdfa((PdfaLevel)bad));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("PDF/A level", ex.Message);
        }
        Assert.Contains("pdfaid", Encoding.Latin1.GetString(doc.Render()));
        using var disposed = new PdfDocument();
        disposed.Dispose();
        Assert.Throws<ObjectDisposedException>(() => disposed.SetPdfa(PdfaLevel.A4));
    }

    [Fact]
    public void TableInACustomFontChecksItsArguments()
    {
        using var one = new PdfDocument();
        using var two = new PdfDocument();
        var font = one.AddFont(FixtureFont());
        using var table = new PdfTable(new[] { 100f }, 10f);
        table.SetHeader("AB").AddRow("A");
        Assert.Throws<ArgumentNullException>(() => one.AddTable(null!, font));
        Assert.Throws<ArgumentNullException>(() => one.AddTable(table, (PdfCustomFont)null!));
        Assert.Equal("font", Assert.Throws<ArgumentException>(() => two.AddTable(table, font)).ParamName);
        one.AddTable(table, font);
        Assert.Contains("/Type0", Encoding.Latin1.GetString(one.Render()));
        CheckValidTemp(one.Render());
    }

    private const string UaSvg = "<svg viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\"/></svg>";

    private static byte[] UaPixels() => new byte[4 * 4 * 3];

    private static PdfDocument PdfUaDocument(out PdfCustomFont font)
    {
        var doc = new PdfDocument();
        doc.SetPdfUa(PdfUaLevel.Ua2).SetMetadata(PdfMetadataField.Title, "PDF/UA from .NET")
           .SetMetadata(PdfMetadataField.Language, "en-GB");
        font = doc.AddFont(FixtureFont());
        return doc;
    }

    [Fact]
    public void PdfUaFileIsTaggedAndPassesQpdf()
    {
        using var doc = PdfUaDocument(out var font);
        Assert.Same(doc, doc.AddText("ABC", font, 18f).HeadingLast(1));
        doc.AddText("DEA BCD", font, 12f);
        Assert.Same(doc, doc.AddRawImage(4, 4, 3, UaPixels(), 50f).AltLast("A grey gradient"));
        doc.AddSvg(UaSvg, 50f).AltLast("A square");
        Assert.Same(doc, doc.AddSvg(UaSvg, 50f).ArtifactLast());
        doc.AddText("ECA", font, 14f).HeadingLast(2);
        var pdf = doc.Render();
        var text = Encoding.Latin1.GetString(pdf);
        Assert.Contains("/StructTreeRoot", text);
        Assert.Contains("/MarkInfo", text);
        Assert.Contains("pdfuaid:part", text);
        Assert.Contains("/Alt (A grey gradient)", text);
        Assert.Contains("/Alt (A square)", text);
        Assert.Contains("/Lang (en-GB)", text);
        CheckValidTemp(pdf);
        Assert.Equal(pdf, doc.Render());
    }

    [Fact]
    public void PdfUaRefusalsNameTheBlock()
    {
        // Text in a built-in face.
        using var doc = PdfUaDocument(out var font);
        doc.AddText("ABC", font, 12f).AddText("built-in", PdfFont.Courier, 12f);
        var ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("block 1 (text)", ex.Message);

        // An image with neither alternative text nor a decorative mark; a role lifts the refusal.
        using var img = PdfUaDocument(out _);
        img.AddRawImage(4, 4, 3, UaPixels(), 50f);
        ex = Assert.Throws<PdfException>(() => img.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("block 0 (image)", ex.Message);
        img.AltLast("A grey gradient");
        CheckValidTemp(img.Render());

        // A heading level that skips: the first heading is 1.
        using var skip = PdfUaDocument(out var skipFont);
        skip.AddText("ABC", skipFont, 12f).HeadingLast(2);
        ex = Assert.Throws<PdfException>(() => skip.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("block 0 (text)", ex.Message);

        // A missing title or language.
        using var bare = new PdfDocument();
        bare.SetPdfUa(PdfUaLevel.Ua2);
        bare.AddText("ABC", bare.AddFont(FixtureFont()), 12f);
        Assert.Equal(-4, Assert.Throws<PdfException>(() => bare.Render()).Code);
    }

    [Fact]
    public void PdfUaLevelsOtherThanOffAndUa2AreRejectedAndKeepTheOldLevel()
    {
        using var doc = PdfUaDocument(out var font);
        doc.AddText("ABC", font, 12f);
        foreach (var bad in new[] { 1, -1, 3, 4, int.MaxValue, int.MinValue })
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetPdfUa((PdfUaLevel)bad));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("PDF/UA level", ex.Message);
        }
        Assert.Contains("/StructTreeRoot", Encoding.Latin1.GetString(doc.Render()));
        doc.SetPdfUa(PdfUaLevel.Off);
        var plain = Encoding.Latin1.GetString(doc.Render());
        Assert.DoesNotContain("/StructTreeRoot", plain);
        Assert.DoesNotContain("pdfuaid", plain);
    }

    [Fact]
    public void PdfUaRolesAreRejectedImmediatelyAndLeaveTheDocumentUnchanged()
    {
        using var doc = PdfUaDocument(out var font);
        // No block yet.
        foreach (var act in new Action[] { () => doc.HeadingLast(1), () => doc.AltLast("a"), () => doc.ArtifactLast() })
        {
            var ex = Assert.Throws<PdfException>(act);
            Assert.Equal(-3, ex.Code);
            Assert.Contains("no block", ex.Message);
        }

        // Text: heading levels 1 to 6 only, no alternative text, one role.
        doc.AddText("ABC", font, 18f);
        foreach (var bad in new[] { -1, 0, 7, 256, int.MaxValue, int.MinValue })
        {
            var ex = Assert.Throws<PdfException>(() => doc.HeadingLast(bad));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("1 to 6", ex.Message);
        }
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AltLast("text takes no alt")).Code);
        doc.HeadingLast(1);
        Assert.Contains("already has a role", Assert.Throws<PdfException>(() => doc.HeadingLast(2)).Message);
        Assert.Contains("already has a role", Assert.Throws<PdfException>(() => doc.ArtifactLast()).Message);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AltLast("a")).Code);

        // Image: no heading, alternative text rules, one role.
        doc.AddRawImage(4, 4, 3, UaPixels(), 50f);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.HeadingLast(1)).Code);
        foreach (var bad in new[] { "", "   ", "bell\a", new string('a', 1025) })
        {
            var ex = Assert.Throws<PdfException>(() => doc.AltLast(bad));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("alternative text", ex.Message);
        }
        Assert.Throws<ArgumentNullException>(() => doc.AltLast(null!));
        Assert.Throws<ArgumentException>(() => doc.AltLast("a\0b"));
        doc.AltLast("A grey gradient");
        Assert.Contains("already has a role", Assert.Throws<PdfException>(() => doc.AltLast("again")).Message);
        Assert.Contains("already has a role", Assert.Throws<PdfException>(() => doc.ArtifactLast()).Message);

        // A page break is a block that takes no role.
        doc.AddPageBreak();
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.ArtifactLast()).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AltLast("a")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.HeadingLast(1)).Code);

        // The rejected calls left the document renderable.
        CheckValidTemp(doc.Render());
    }

    [Fact]
    public void PdfUaRolesAreIgnoredWhenPdfUaIsOff()
    {
        using var doc = new PdfDocument();
        doc.AddText("Title").HeadingLast(3); // would skip levels if PDF/UA were on
        doc.AddRawImage(4, 4, 3, UaPixels(), 50f).ArtifactLast();
        doc.AddSvg(UaSvg, 50f).AltLast("A square");
        var pdf = doc.Render();
        var text = Encoding.Latin1.GetString(pdf);
        foreach (var not in new[] { "/StructTreeRoot", "/MarkInfo", "pdfuaid", "/Alt" })
            Assert.DoesNotContain(not, text);
        CheckValidTemp(pdf);
    }

    [Fact]
    public void PdfUaMethodsOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.SetPdfUa(PdfUaLevel.Ua2));
        Assert.Throws<ObjectDisposedException>(() => doc.HeadingLast(1));
        Assert.Throws<ObjectDisposedException>(() => doc.AltLast("a"));
        Assert.Throws<ObjectDisposedException>(() => doc.ArtifactLast());
    }

    private static byte[] FormPixels() => Enumerable.Range(0, 12).Select(i => (byte)(i * 20)).ToArray();

    [Fact]
    public void AnnotatedBlocksAndAFormRenderAndPassQpdf()
    {
        using var doc = new PdfDocument();
        doc.AddText("A marked paragraph.").LinkLastToUri("https://example.com/a");
        foreach (var kind in new[] { PdfAnnotKind.Highlight, PdfAnnotKind.Underline, PdfAnnotKind.StrikeOut, PdfAnnotKind.Note })
            Assert.Same(doc, doc.AnnotateLast(kind, "comment"));
        doc.AddRawImage(2, 2, 3, FormPixels(), 40f).AnnotateLast(PdfAnnotKind.Note, "an image note");
        doc.AddTextField("full_name", "Ann", 200f, 20f, new PdfFieldOptions { Required = true, Tooltip = "Your name" });
        doc.AddTextField("notes", "a\nb", 300f, 60f, new PdfFieldOptions { Multiline = true, ReadOnly = true });
        Assert.Same(doc, doc.AddCheckbox("agree", true, 14f));
        doc.AddRadio("size", "small").AddRadio("size", "large", true);
        doc.AddDropdown("colour", new[] { "red", "green", "blue" }, 1, 150f);
        var path = CheckValid("dotnet_annotations_form.pdf", doc.Render());
        var text = QdfText(path);
        foreach (var needle in new[] { "/Subtype /Highlight", "/Subtype /Underline", "/Subtype /StrikeOut", "/Subtype /Text", "/AcroForm", "/TU (Your name)", "/V /large" })
            Assert.Contains(needle, text);
        foreach (var name in new[] { "full_name", "notes", "agree", "size", "colour" })
            Assert.Contains($"/T ({name})", text);
        Assert.Equal(6, text.Split("/Subtype /Widget").Length - 1);
    }

    [Fact]
    public void ListBoxPushButtonsAndSignatureFieldRenderAndPassQpdf()
    {
        using var doc = new PdfDocument();
        doc.AddListbox("fruit", new[] { "apple", "pear", "plum" }, new[] { 0, 2 }, 200f, 80f, new PdfFieldOptions { MultiSelect = true, Tooltip = "Fruit" });
        doc.AddListbox("single", new[] { "a", "b" });
        Assert.Same(doc, doc.AddPushButton("go", "Send", PdfButtonAction.Submit, "https://example.com/submit"));
        doc.AddPushButton("clear", "Clear", PdfButtonAction.Reset);
        doc.AddPushButton("web", "Open", PdfButtonAction.Uri, "https://example.com/");
        doc.AddPushButton("nothing", "Nothing");
        Assert.Same(doc, doc.AddSignatureField("sig", 200f, 50f, new PdfFieldOptions { Required = true, Tooltip = "Sign here" }));
        var path = CheckValid("dotnet_listbox_button_signature.pdf", doc.Render());
        var text = QdfText(path);
        foreach (var name in new[] { "fruit", "single", "go", "clear", "web", "nothing", "sig" })
            Assert.Contains($"/T ({name})", text);
        Assert.Contains("/FT /Sig", text);
        Assert.Equal(7, text.Split("/Subtype /Widget").Length - 1);
    }

    [Fact]
    public void ListBoxPushButtonAndSignatureArgumentErrorsThrowCodeMinus3()
    {
        using var doc = new PdfDocument().AddText("x");
        foreach (var sel in new[] { -1, -2, int.MinValue })
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddListbox("l", new[] { "a" }, new[] { sel })).Code);
        // A missing target is a null argument of the C ABI: code -1, not -3.
        Assert.Equal(-1, Assert.Throws<PdfException>(() => doc.AddPushButton("b", "B", PdfButtonAction.Submit)).Code);
        Assert.Equal(-1, Assert.Throws<PdfException>(() => doc.AddPushButton("b", "B", PdfButtonAction.Uri)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddPushButton("b", "B", PdfButtonAction.None, "https://example.com/")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddPushButton("b", "B", PdfButtonAction.Reset, "https://example.com/")).Code);
        var multi = new PdfFieldOptions { MultiSelect = true };
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddTextField("t", null, 100f, 20f, multi)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddCheckbox("c", false, 14f, multi)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddDropdown("d", new[] { "a" }, null, 200f, 20f, multi)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddPushButton("b", "B", PdfButtonAction.None, null, 120f, 24f, multi)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddSignatureField("s", 200f, 50f, multi)).Code);
        foreach (var bad in new[] { 0f, -1f, float.NaN })
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddSignatureField("s", bad)).Code);
        Assert.Throws<ArgumentNullException>(() => doc.AddListbox("l", null!));
        Assert.Throws<ArgumentNullException>(() => doc.AddPushButton("b", null!));
        Assert.DoesNotContain("/AcroForm", PdfText(doc.Render()));
    }

    [Fact]
    public void RefusedAnnotationsAndFieldArgumentsThrowCodeMinus3AndChangeNothing()
    {
        using var doc = new PdfDocument();
        var ex = Assert.Throws<PdfException>(() => doc.AnnotateLast(PdfAnnotKind.Note, "n")); // no block
        Assert.Equal(-3, ex.Code);
        Assert.Contains("bad annotation", ex.Message);
        doc.AddText("x");
        var before = doc.Render();
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AnnotateLast((PdfAnnotKind)4, "x")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AnnotateLast((PdfAnnotKind)(-1), "x")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AnnotateLast(PdfAnnotKind.Highlight, "")).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AnnotateLast(PdfAnnotKind.Highlight, new string('x', 4097))).Code);
        Assert.Equal(before, doc.Render());
        doc.AnnotateLast(PdfAnnotKind.Highlight, "once");
        Assert.Contains("bad annotation", Assert.Throws<PdfException>(() => doc.AnnotateLast(PdfAnnotKind.Highlight, "twice")).Message);
        doc.AddRawImage(2, 2, 3, FormPixels(), 40f);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AnnotateLast(PdfAnnotKind.Underline, "x")).Code);

        foreach (var bad in new[] { 0f, -1f, float.NaN, float.PositiveInfinity })
        {
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddTextField("t", null, bad, 20f)).Code);
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddTextField("t", null, 100f, bad)).Code);
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddCheckbox("c", false, bad)).Code);
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddRadio("g", "a", false, bad)).Code);
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddDropdown("d", new[] { "a" }, null, bad)).Code);
        }
        var multiline = new PdfFieldOptions { Multiline = true };
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddCheckbox("c", false, 14f, multiline)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddRadio("g", "a", false, 14f, multiline)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddDropdown("d", new[] { "a" }, null, 200f, 20f, multiline)).Code);
        foreach (var sel in new[] { -2, int.MinValue })
            Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.AddDropdown("d", new[] { "a" }, sel)).Code);

        Assert.DoesNotContain("/AcroForm", PdfText(doc.Render()));
    }

    [Fact]
    public void FieldAndAnnotationArgumentChecksThrowBeforeTheDocumentChanges()
    {
        using var doc = new PdfDocument().AddText("x");
        Assert.Throws<ArgumentNullException>(() => doc.AnnotateLast(PdfAnnotKind.Note, null!));
        Assert.Throws<ArgumentException>(() => doc.AnnotateLast(PdfAnnotKind.Note, "a\0b"));
        Assert.Throws<ArgumentNullException>(() => doc.AddTextField(null!));
        Assert.Throws<ArgumentException>(() => doc.AddTextField("a\0b"));
        Assert.Throws<ArgumentException>(() => doc.AddTextField("t", "v\0"));
        Assert.Throws<ArgumentException>(() => doc.AddTextField("t", null, 100f, 20f, new PdfFieldOptions { Tooltip = "a\0" }));
        Assert.Throws<ArgumentNullException>(() => doc.AddCheckbox(null!));
        Assert.Throws<ArgumentNullException>(() => doc.AddRadio("g", null!));
        Assert.Throws<ArgumentNullException>(() => doc.AddRadio(null!, "a"));
        Assert.Throws<ArgumentNullException>(() => doc.AddDropdown("d", null!));
        Assert.Throws<ArgumentNullException>(() => doc.AddDropdown("d", new string[] { null! }));
        Assert.Throws<ArgumentException>(() => doc.AddDropdown("d", new[] { "a\0" }));
        Assert.DoesNotContain("/AcroForm", PdfText(doc.Render()));
    }

    [Fact]
    public void FieldRulesAreCheckedByRenderWithTheBlockInTheMessage()
    {
        static string Fails(Action<PdfDocument> build)
        {
            using var doc = new PdfDocument();
            build(doc);
            var ex = Assert.Throws<PdfException>(() => doc.Render());
            Assert.Equal(-4, ex.Code);
            return ex.Message;
        }

        var msg = Fails(d => d.AddTextField("a").AddCheckbox("a"));
        Assert.Contains("bad field", msg);
        Assert.Contains("block 1", msg);
        Assert.Contains("\"a\"", msg);
        Assert.Contains("a.b", Fails(d => d.AddTextField("a.b")));
        Assert.Contains("single-line", Fails(d => d.AddTextField("t", "a\nb")));
        Assert.Contains("out of range", Fails(d => d.AddDropdown("d", new[] { "a" }, 1)));
        Assert.Contains("options", Fails(d => d.AddDropdown("d", Array.Empty<string>())));
        Assert.Contains("495", Fails(d => d.AddTextField("t", null, 500f)));
        Assert.Contains("selected", Fails(d => d.AddRadio("g", "a", true).AddRadio("g", "b", true)));
        Assert.Contains("twice", Fails(d => d.AddRadio("g", "a").AddRadio("g", "a")));
    }

    [Fact]
    public void APdfAFileRefusesFields()
    {
        using var doc = new PdfDocument();
        doc.AddCheckbox("c", false, 14f, new PdfFieldOptions { Tooltip = "box" }).SetPdfa(PdfaLevel.A4);
        var ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("Helvetica", ex.Message);
    }

    [Fact]
    public void AnnotationAndFieldMethodsOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.AnnotateLast(PdfAnnotKind.Note, "n"));
        Assert.Throws<ObjectDisposedException>(() => doc.AddTextField("t"));
        Assert.Throws<ObjectDisposedException>(() => doc.AddCheckbox("c"));
        Assert.Throws<ObjectDisposedException>(() => doc.AddRadio("g", "a"));
        Assert.Throws<ObjectDisposedException>(() => doc.AddDropdown("d", new[] { "a" }));
    }

    private const string HtmlPage = "<h1>Report</h1>\n<p>Hello world</p>\n<p><a href=\"https://example.com/x\">Read more</a></p>";

    [Fact]
    public void AddHtmlRendersAPageWhoseTextAndLinkReadBack()
    {
        using var doc = new PdfDocument();
        Assert.Same(doc, doc.AddHtml(HtmlPage));
        var path = CheckValid("dotnet_html.pdf", doc.Render());
        Assert.Equal(1, PageCount(path));
        var text = QdfText(path);
        Assert.Contains("(Report) Tj", text);
        Assert.Contains("(Hello world) Tj", text);
        Assert.Contains("(Read more) Tj", text);
        Assert.Contains("/URI (https://example.com/x)", text);
        Assert.DoesNotContain("/Outlines", text);

        // Appends after what the document holds.
        doc.AddHtml("<p>Second</p>");
        var both = QdfText(CheckValid("dotnet_html_two.pdf", doc.Render()));
        Assert.True(both.IndexOf("(Report) Tj", StringComparison.Ordinal) < both.IndexOf("(Second) Tj", StringComparison.Ordinal));
    }

    [Fact]
    public void AddHtmlBookmarksFlagAddsAnOutlineForTheHeadings()
    {
        using var doc = new PdfDocument();
        doc.AddHtml(HtmlPage, bookmarks: true);
        var text = QdfText(CheckValid("dotnet_html_bookmarks.pdf", doc.Render()));
        Assert.Contains("/Outlines", text);
        Assert.Contains("/Title (Report)", text);
    }

    [Fact]
    public void AddHtmlErrorsNameTheLineAndLeaveTheDocumentUnchanged()
    {
        using var doc = new PdfDocument();
        doc.AddText("Existing").AddHtml("<p>kept</p>");
        var before = doc.Render();
        foreach (var (page, line, what) in new[]
        {
            ("<html lang=\"fr\"><head><title>New</title></head><body>\n<h1>T</h1>\n<p style=\"float: left\">x</p></body></html>", "line 3", "float"),
            ("<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>", "line 3", "script"),
            ("<h1>T</h1>\n<p>x <b>y</b> z</p>", "line 2", "split"),
            ("<p>ok</p>\n<p>unclosed", "line 2", "p"),
        })
        {
            var ex = Assert.Throws<PdfException>(() => doc.AddHtml(page, bookmarks: true));
            Assert.Equal(-4, ex.Code);
            Assert.Contains("bad html", ex.Message);
            Assert.Contains(line, ex.Message);
            Assert.Contains(what, ex.Message);
            Assert.Equal(before, doc.Render());
        }

        var tooBig = Assert.Throws<PdfException>(() => doc.AddHtml("<p>" + new string('a', 16 * 1024 * 1024) + "</p>"));
        Assert.Equal(-4, tooBig.Code);
        Assert.Contains("limit", tooBig.Message);
        Assert.Equal(before, doc.Render());
    }

    [Fact]
    public void AddHtmlChecksItsArguments()
    {
        using var doc = new PdfDocument();
        Assert.Throws<ArgumentNullException>(() => doc.AddHtml(null!));
        Assert.Throws<ArgumentException>(() => doc.AddHtml("<p>\ud800</p>"));
        var gone = new PdfDocument();
        gone.Dispose();
        Assert.Throws<ObjectDisposedException>(() => gone.AddHtml("<p>x</p>"));
    }

    [Fact]
    public void NameFontLetsFontFamilyUseAnAddedFontAndRefusesADuplicate()
    {
        using var doc = new PdfDocument();
        var regular = doc.AddFont(FixtureFont());
        var bold = doc.AddFont(FixtureFont());
        Assert.Same(doc, doc.NameFont("Test", regular));
        var dup = Assert.Throws<PdfException>(() => doc.NameFont("test", bold));
        Assert.Equal(-3, dup.Code);
        Assert.Contains("bad font", dup.Message);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.NameFont("a,b", bold)).Code);
        Assert.Equal(-3, Assert.Throws<PdfException>(() => doc.NameFont("", bold)).Code);
        doc.NameFont("Test Bold", bold);

        doc.AddHtml("<p style=\"font-family: Test\">ABC</p>\n<p style=\"font-family: Test Bold\">ABC</p>");
        var pdf = doc.Render();
        Assert.Contains("/Type0", Encoding.Latin1.GetString(pdf));
        CheckValidTemp(pdf);

        var unknown = Assert.Throws<PdfException>(() => doc.AddHtml("<p>ok</p>\n<p style=\"font-family: Nowhere\">x</p>"));
        Assert.Equal(-4, unknown.Code);
        Assert.Contains("line 2", unknown.Message);
        Assert.Contains("Nowhere", unknown.Message);
        Assert.Equal(pdf, doc.Render());
    }

    [Fact]
    public void NameFontChecksItsArguments()
    {
        using var one = new PdfDocument();
        using var two = new PdfDocument();
        var font = one.AddFont(FixtureFont());
        Assert.Equal("font", Assert.Throws<ArgumentException>(() => two.NameFont("Test", font)).ParamName);
        Assert.Throws<ArgumentNullException>(() => one.NameFont(null!, font));
        Assert.Throws<ArgumentNullException>(() => one.NameFont("Test", null!));
        Assert.Throws<ArgumentException>(() => one.NameFont("Te\0st", font));
        one.Dispose();
        Assert.Throws<ObjectDisposedException>(() => one.NameFont("Test", font));
    }
}
