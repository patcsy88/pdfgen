using System.Runtime.InteropServices;

namespace PdfGen;

/// <summary>The four built-in faces. Values match the C ABI font codes.</summary>
public enum PdfFont
{
    Helvetica = 0,
    HelveticaBold = 1,
    Courier = 2,
    CourierBold = 3,
}

/// <summary>
/// The per-document limits. Each has a default that is also its ceiling; <see cref="PdfDocument.SetLimit"/>
/// accepts any value from the limit's floor up to the ceiling. Values match the C ABI limit ids.
/// </summary>
public enum PdfLimit
{
    /// <summary>Pages rendered. Default and ceiling 10000, lowest value 1.</summary>
    Pages = 0,
    /// <summary>Document-wide total of bytes of uncompressed page content, image data and font files used. Checked when a font is added (the font files held together must stay within it) and when the document is rendered. Default and ceiling 268435456 (256 MiB), lowest value 1.</summary>
    ContentBytes = 1,
    /// <summary>Columns of a table. Default and ceiling 256, lowest value 1.</summary>
    Columns = 2,
    /// <summary>Fonts added with <see cref="PdfDocument.AddFont"/>. Default and ceiling 64, lowest value 0.</summary>
    Fonts = 3,
    /// <summary>Size of one font file in bytes. Default and ceiling 16777216 (16 MiB), lowest value 1.</summary>
    FontFileBytes = 4,
}

/// <summary>
/// A TrueType font added with <see cref="PdfDocument.AddFont"/>. It is valid for that document only; using it
/// with another document throws <see cref="ArgumentException"/>, and using it after its document is disposed
/// throws <see cref="ObjectDisposedException"/>.
/// </summary>
public sealed class PdfCustomFont
{
    internal PdfDocument Owner { get; }
    internal int Code { get; }

    internal PdfCustomFont(PdfDocument owner, int code)
    {
        Owner = owner;
        Code = code;
    }
}

/// <summary>Raised when the native library reports an error.</summary>
public sealed class PdfException : Exception
{
    /// <summary>Negative PDFGEN_ERR_* code from the C ABI.</summary>
    public int Code { get; }

    public PdfException(int code, string message) : base(message) => Code = code;
}

internal static class Interop
{
    internal static void Check(int rc)
    {
        if (rc == Native.Ok) return;
        throw new PdfException(rc, LastError());
    }

    internal static string LastError() =>
        Marshal.PtrToStringUTF8(Native.pdfgen_last_error()) ?? "";

    /// <summary>
    /// Rejects a string the C side would read only up to its first NUL. The other wrappers refuse it too: a
    /// silent cut would drop the rest of the text from the report.
    /// </summary>
    internal static string NoNul(string s, string paramName) =>
        s.Contains('\0') ? throw new ArgumentException("string contains a NUL character", paramName) : s;

    /// <summary>Runs <paramref name="use"/> with NUL-terminated UTF-8 copies of <paramref name="cells"/>.</summary>
    internal static int WithUtf8(IReadOnlyList<string> cells, Func<IntPtr[], int> use)
    {
        ArgumentNullException.ThrowIfNull(cells);
        foreach (var c in cells)
            NoNul(c ?? throw new ArgumentNullException(nameof(cells)), nameof(cells));
        var ptrs = new IntPtr[cells.Count];
        try
        {
            for (int i = 0; i < ptrs.Length; i++)
                ptrs[i] = Marshal.StringToCoTaskMemUTF8(cells[i]);
            return use(ptrs);
        }
        finally
        {
            foreach (var p in ptrs) if (p != IntPtr.Zero) Marshal.FreeCoTaskMem(p);
        }
    }
}

/// <summary>
/// A table under construction. Dispose it after adding it to a document. Every native call and
/// <see cref="Dispose"/> hold the object's gate, so Dispose from another thread waits for a call in flight.
/// </summary>
public sealed class PdfTable : IDisposable
{
    private IntPtr _handle;
    internal readonly object Gate = new();

    public PdfTable(IReadOnlyList<float> columnWidths, float fontSize = 10f)
    {
        ArgumentNullException.ThrowIfNull(columnWidths);
        var w = columnWidths.ToArray();
        _handle = Native.pdfgen_table_new(w, (UIntPtr)w.Length, fontSize);
        if (_handle == IntPtr.Zero) throw new PdfException(-3, Interop.LastError());
    }

    /// <summary>The native handle. The caller must hold <see cref="Gate"/> for as long as it uses it.</summary>
    internal IntPtr Handle => _handle != IntPtr.Zero ? _handle : throw new ObjectDisposedException(nameof(PdfTable));

    public PdfTable SetHeader(params string[] cells)
    {
        lock (Gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithUtf8(cells, p => Native.pdfgen_table_set_header(h, p, (UIntPtr)p.Length)));
            GC.KeepAlive(this);
        }
        return this;
    }

    public PdfTable AddRow(params string[] cells)
    {
        lock (Gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithUtf8(cells, p => Native.pdfgen_table_add_row(h, p, (UIntPtr)p.Length)));
            GC.KeepAlive(this);
        }
        return this;
    }

    public void Dispose()
    {
        lock (Gate)
        {
            var h = _handle;
            _handle = IntPtr.Zero;
            if (h != IntPtr.Zero) Native.pdfgen_table_free(h);
        }
        GC.SuppressFinalize(this);
    }

    ~PdfTable() => Dispose();
}

/// <summary>
/// A document being built. Every native call and <see cref="Dispose"/> hold the object's gate, so Dispose from
/// another thread waits for a call in flight; the native object itself is still not safe for concurrent use.
/// </summary>
public sealed class PdfDocument : IDisposable
{
    private IntPtr _handle;
    private readonly object _gate = new();

    public PdfDocument()
    {
        _handle = Native.pdfgen_doc_new();
        if (_handle == IntPtr.Zero) throw new PdfException(-4, "pdfgen_doc_new returned null");
    }

    /// <summary>Version of the native library.</summary>
    public static string NativeVersion => Marshal.PtrToStringUTF8(Native.pdfgen_version()) ?? "";

    /// <summary>The native handle. The caller must hold <c>_gate</c> for as long as it uses it.</summary>
    private IntPtr Handle => _handle != IntPtr.Zero ? _handle : throw new ObjectDisposedException(nameof(PdfDocument));

    /// <summary>
    /// Sets a limit of this document, up to its ceiling. Call it before <see cref="AddFont"/>: the font
    /// limits and the content-bytes limit apply when a font is added; pages, columns and content bytes apply
    /// when the document is rendered, where exceeding one makes <see cref="Render"/> throw
    /// <see cref="PdfException"/>. A value outside the range documented on
    /// <see cref="PdfLimit"/>, an unknown limit, or a limit the fonts already added do not fit (more fonts than
    /// <see cref="PdfLimit.Fonts"/>, a font file larger than <see cref="PdfLimit.FontFileBytes"/>, or font files
    /// together above <see cref="PdfLimit.ContentBytes"/>) throws <see cref="PdfException"/> (code -3) and keeps
    /// the old value. A negative <paramref name="value"/> throws <see cref="ArgumentOutOfRangeException"/>.
    /// </summary>
    public PdfDocument SetLimit(PdfLimit limit, long value)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(value);
        // On a 32-bit process a value above nuint.MaxValue is out of range for every limit; clamping keeps it
        // so (native rejects it) instead of wrapping into a valid one.
        var native = (UIntPtr)Math.Min((ulong)value, (ulong)UIntPtr.MaxValue);
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_limit(Handle, (int)limit, native));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>The current value of a limit of this document; <see cref="PdfException"/> for an unknown limit.</summary>
    public long GetLimit(PdfLimit limit)
    {
        UIntPtr value;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_limit(Handle, (int)limit, out value));
            GC.KeepAlive(this);
        }
        return (long)(ulong)value;
    }

    public PdfDocument AddText(string text, PdfFont font = PdfFont.Helvetica, float size = 12f)
    {
        ArgumentNullException.ThrowIfNull(text);
        Interop.NoNul(text, nameof(text));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(text);
            try { Interop.Check(Native.pdfgen_doc_add_text(h, p, (int)font, size)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a font to embed from the bytes of a TrueType file (a single font with glyf outlines; not CFF/OpenType,
    /// a collection or a variable font). The bytes are copied. The returned handle is valid for this document
    /// only; pass it to <see cref="AddText(string, PdfCustomFont, float)"/>. Only the glyphs the document uses are
    /// embedded. There is no text shaping (no kerning, ligatures, bidirectional text or complex scripts). The
    /// caller is responsible for the font's licence; a font whose OS/2 fsType forbids embedding, subsetting or
    /// outlines is rejected, as is a file that is not a usable font (<see cref="PdfException"/>).
    /// </summary>
    public PdfCustomFont AddFont(byte[] fontData)
    {
        ArgumentNullException.ThrowIfNull(fontData);
        int code;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_font(Handle, fontData, (UIntPtr)fontData.Length, out code));
            GC.KeepAlive(this);
        }
        return new PdfCustomFont(this, code);
    }

    /// <summary>
    /// Adds wrapped text in a font from <see cref="AddFont"/>. Throws <see cref="ArgumentException"/> if the font
    /// belongs to another document.
    /// </summary>
    public PdfDocument AddText(string text, PdfCustomFont font, float size = 12f)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(font);
        Interop.NoNul(text, nameof(text));
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(text);
            try { Interop.Check(Native.pdfgen_doc_add_text(h, p, font.Code, size)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    public PdfDocument AddPageBreak()
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_page_break(Handle));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>Adds 8-bit RGB (<paramref name="channels"/> = 3) or gray (1) pixels, drawn <paramref name="widthPt"/> points wide.</summary>
    public PdfDocument AddRawImage(int width, int height, int channels, byte[] pixels, float widthPt)
    {
        ArgumentNullException.ThrowIfNull(pixels);
        if (width < 0 || height < 0 || channels < 0) throw new ArgumentOutOfRangeException(nameof(width));
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_image_raw(
                Handle, (uint)width, (uint)height, (uint)channels, pixels, (UIntPtr)pixels.Length, widthPt));
            GC.KeepAlive(this);
        }
        return this;
    }

    public PdfDocument AddJpeg(byte[] jpeg, float widthPt)
    {
        ArgumentNullException.ThrowIfNull(jpeg);
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_image_jpeg(Handle, jpeg, (UIntPtr)jpeg.Length, widthPt));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>Copies the table into the document; the caller still owns <paramref name="table"/>.</summary>
    public PdfDocument AddTable(PdfTable table)
    {
        ArgumentNullException.ThrowIfNull(table);
        // Lock order is always document, then table; nothing locks them the other way round.
        lock (_gate)
        lock (table.Gate)
        {
            Interop.Check(Native.pdfgen_doc_add_table(Handle, table.Handle));
            GC.KeepAlive(this);
            GC.KeepAlive(table);
        }
        return this;
    }

    /// <summary>Lays out the document and returns the PDF bytes.</summary>
    public byte[] Render()
    {
        IntPtr data;
        UIntPtr len;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_render(Handle, out data, out len));
            GC.KeepAlive(this);
        }
        try
        {
            var bytes = new byte[checked((int)len)];
            Marshal.Copy(data, bytes, 0, bytes.Length);
            return bytes;
        }
        finally { Native.pdfgen_buffer_free(data, len); }
    }

    public void Save(string path) => File.WriteAllBytes(path, Render());

    public void Dispose()
    {
        lock (_gate)
        {
            var h = _handle;
            _handle = IntPtr.Zero;
            if (h != IntPtr.Zero) Native.pdfgen_doc_free(h);
        }
        GC.SuppressFinalize(this);
    }

    ~PdfDocument() => Dispose();
}
