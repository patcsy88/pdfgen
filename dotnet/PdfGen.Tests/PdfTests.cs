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
}
