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
/// The document properties settable with <see cref="PdfDocument.SetMetadata"/>. Values match the C ABI
/// <c>PDFGEN_META_*</c> ids. The text fields hold up to 64 KiB of UTF-8 each; <see cref="Language"/> is a BCP 47
/// tag such as <c>en-GB</c>; <see cref="Created"/> and <see cref="Modified"/> are ISO 8601 date-times.
/// </summary>
public enum PdfMetadataField
{
    /// <summary>The document title.</summary>
    Title = 0,
    /// <summary>The author.</summary>
    Author = 1,
    /// <summary>The subject (description).</summary>
    Subject = 2,
    /// <summary>The keywords, as one string.</summary>
    Keywords = 3,
    /// <summary>The tool that made the source content.</summary>
    Creator = 4,
    /// <summary>The library or program that wrote the PDF.</summary>
    Producer = 5,
    /// <summary>The document language, a BCP 47 tag of the form <c>[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*</c>, at most 35 characters.</summary>
    Language = 6,
    /// <summary>The creation date and time: <c>YYYY-MM-DDTHH:MM:SS</c> followed by <c>Z</c> or <c>+HH:MM</c> / <c>-HH:MM</c>, no fractional seconds.</summary>
    Created = 7,
    /// <summary>The modification date and time, in the same form as <see cref="Created"/>.</summary>
    Modified = 8,
}

/// <summary>
/// The six places for header and footer text, settable with <see cref="PdfDocument.SetPageText"/>. Values match
/// the C ABI <c>PDFGEN_SLOT_*</c> ids. A header text sits on a baseline 30 pt from the top edge, a footer text
/// 30 pt from the bottom edge; left text starts at x = 50, right text ends at x = 545, centre text is centred.
/// </summary>
public enum PdfPageSlot
{
    /// <summary>Left of the header.</summary>
    HeaderLeft = 0,
    /// <summary>Centre of the header.</summary>
    HeaderCenter = 1,
    /// <summary>Right of the header.</summary>
    HeaderRight = 2,
    /// <summary>Left of the footer.</summary>
    FooterLeft = 3,
    /// <summary>Centre of the footer.</summary>
    FooterCenter = 4,
    /// <summary>Right of the footer.</summary>
    FooterRight = 5,
}

/// <summary>The two bands of <see cref="PdfPageSlot"/>, styled with <see cref="PdfDocument.SetPageBandStyle(PdfBand, PdfFont, float)"/>. Values match the C ABI <c>PDFGEN_BAND_*</c> ids.</summary>
public enum PdfBand
{
    /// <summary>The header band.</summary>
    Header = 0,
    /// <summary>The footer band.</summary>
    Footer = 1,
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

    /// <summary>
    /// Sets one document property, or clears it when <paramref name="value"/> is <c>null</c> or empty. There is
    /// no getter: the caller knows what it set. Set properties before <see cref="Render"/>; a document that sets
    /// none renders without any metadata and no value comes from the clock or the environment. A text field
    /// holds at most 64 KiB of UTF-8 and no control character other than TAB, LF and CR.
    /// <see cref="PdfMetadataField.Created"/> and <see cref="PdfMetadataField.Modified"/> take an ISO 8601 string
    /// (<c>2026-11-29T14:45:26+08:00</c> or <c>...Z</c>); use <see cref="SetCreated"/> and
    /// <see cref="SetModified"/> to pass a <see cref="DateTimeOffset"/>. An unknown field or a rejected value
    /// (control character, too long, bad language tag, bad date) throws <see cref="PdfException"/> (code -3) and
    /// keeps the old value. A value containing a NUL character throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument SetMetadata(PdfMetadataField field, string? value)
    {
        if (value is not null) Interop.NoNul(value, nameof(value));
        lock (_gate)
        {
            var h = Handle;
            // Null gives a null pointer, which clears the field like an empty string.
            var p = Marshal.StringToCoTaskMemUTF8(value);
            try { Interop.Check(Native.pdfgen_doc_set_metadata(h, (int)field, p)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the text of one header or footer slot, or clears it when <paramref name="text"/> is <c>null</c> or
    /// empty. A text is at most 1024 bytes of UTF-8, has no control character except TAB (drawn as a space), and
    /// may hold <c>{page}</c> (the page number), <c>{pages}</c> (the number of the last page), <c>{{</c> and
    /// <c>}}</c> (a literal brace); any other brace is rejected. There is no getter. A document whose slots are
    /// all empty renders as before; <see cref="Render"/> throws <see cref="PdfException"/> if the slots of a band
    /// overlap on some page or one is wider than 495 pt. An unknown slot or a rejected text throws
    /// <see cref="PdfException"/> (code -3) and keeps the old text. A text containing a NUL character throws
    /// <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument SetPageText(PdfPageSlot slot, string? text)
    {
        if (text is not null) Interop.NoNul(text, nameof(text));
        lock (_gate)
        {
            var h = Handle;
            // Null gives a null pointer, which clears the slot like an empty string.
            var p = Marshal.StringToCoTaskMemUTF8(text);
            try { Interop.Check(Native.pdfgen_doc_set_page_text(h, (int)slot, p)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the font and size of a band (default Helvetica, 9 pt). The size is 1 to 20 points. An unknown band
    /// or a size outside 1 to 20 (or NaN) throws <see cref="PdfException"/> (code -3) and keeps the old style.
    /// </summary>
    public PdfDocument SetPageBandStyle(PdfBand band, PdfFont font, float size) =>
        SetBandStyle(band, (int)font, size);

    /// <summary>
    /// Sets the font, from <see cref="AddFont"/>, and size of a band. Throws <see cref="ArgumentException"/> if
    /// the font belongs to another document; otherwise as <see cref="SetPageBandStyle(PdfBand, PdfFont, float)"/>.
    /// </summary>
    public PdfDocument SetPageBandStyle(PdfBand band, PdfCustomFont font, float size)
    {
        ArgumentNullException.ThrowIfNull(font);
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        return SetBandStyle(band, font.Code, size);
    }

    private PdfDocument SetBandStyle(PdfBand band, int font, float size)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_page_band_style(Handle, (int)band, font, size));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the number <c>{page}</c> shows on the first page (default 1, at most 1000000) and, if
    /// <paramref name="skipFirstPage"/> is true, leaves the first page without header and footer (its number
    /// still counts). A number above 1000000 throws <see cref="PdfException"/> (code -3) and keeps the old values.
    /// </summary>
    public PdfDocument SetPageNumbering(uint firstPageNumber, bool skipFirstPage)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_page_numbering(Handle, firstPageNumber, skipFirstPage ? 1 : 0));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the creation date (<c>/CreationDate</c>, <c>xmp:CreateDate</c>), or clears it when
    /// <paramref name="value"/> is <c>null</c>. The date is written with its own offset (<c>Z</c> for a zero
    /// offset) and fractional seconds are truncated, not rounded. There is no getter; set it before
    /// <see cref="Render"/>.
    /// </summary>
    public PdfDocument SetCreated(DateTimeOffset? value) =>
        SetMetadata(PdfMetadataField.Created, FormatDate(value));

    /// <summary>
    /// Sets the modification date (<c>/ModDate</c>, <c>xmp:ModifyDate</c>), or clears it when
    /// <paramref name="value"/> is <c>null</c>. The date is written with its own offset (<c>Z</c> for a zero
    /// offset) and fractional seconds are truncated, not rounded. There is no getter; set it before
    /// <see cref="Render"/>.
    /// </summary>
    public PdfDocument SetModified(DateTimeOffset? value) =>
        SetMetadata(PdfMetadataField.Modified, FormatDate(value));

    private static string? FormatDate(DateTimeOffset? value)
    {
        if (value is not { } d) return null;
        var s = d.ToString("yyyy-MM-dd'T'HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture);
        var offset = d.Offset;
        if (offset == TimeSpan.Zero) return s + "Z";
        var abs = offset.Duration();
        return s + (offset < TimeSpan.Zero ? '-' : '+') + abs.Hours.ToString("00") + ":" + abs.Minutes.ToString("00");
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
    /// Names the place of the next content (the top of the next text block, table or image, or the current
    /// position if none follows) so <see cref="LinkLastToAnchor"/> can point at it, forward or backward. Add the
    /// anchor before the block it names. A name is 1 to 64 characters of <c>A-Z a-z 0-9 . _ -</c> and unique;
    /// <see cref="Render"/> throws <see cref="PdfException"/> otherwise. A null name throws
    /// <see cref="ArgumentNullException"/>; a name containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument AddAnchor(string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        Interop.NoNul(name, nameof(name));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(name);
            try { Interop.Check(Native.pdfgen_doc_add_anchor(h, p)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a bookmark for the place of the next content. The level is 1 to 8, else <see cref="PdfException"/>
    /// (code -3) at once. The title (1 to 1024 bytes, no control character except TAB, LF, CR) and the level
    /// order (the first bookmark is level 1; a level is at most one more than the previous) are checked by
    /// <see cref="Render"/>, which throws <see cref="PdfException"/>. A null title throws
    /// <see cref="ArgumentNullException"/>; a title containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument AddBookmark(string title, int level)
    {
        ArgumentNullException.ThrowIfNull(title);
        Interop.NoNul(title, nameof(title));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(title);
            try { Interop.Check(Native.pdfgen_doc_add_bookmark(h, p, level)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Makes the most recently added text or image block a link to an external address. The URI is 1 to 2048
    /// printable ASCII bytes with scheme http, https or mailto. Throws <see cref="PdfException"/> (code -3) and
    /// changes nothing if the URI is rejected, there is no such block or it is already a link. A null URI throws
    /// <see cref="ArgumentNullException"/>; a URI containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument LinkLastToUri(string uri) => LinkLast(0, uri, nameof(uri));

    /// <summary>
    /// Makes the most recently added text or image block a link to an anchor of this document, added before or
    /// after it with <see cref="AddAnchor"/>. A name that never appears is found only at <see cref="Render"/>,
    /// which throws <see cref="PdfException"/>. Otherwise as <see cref="LinkLastToUri"/>.
    /// </summary>
    public PdfDocument LinkLastToAnchor(string name) => LinkLast(1, name, nameof(name));

    private PdfDocument LinkLast(int kind, string target, string paramName)
    {
        ArgumentNullException.ThrowIfNull(target, paramName);
        Interop.NoNul(target, paramName);
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(target);
            try { Interop.Check(Native.pdfgen_doc_link_last(h, kind, p)); }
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
