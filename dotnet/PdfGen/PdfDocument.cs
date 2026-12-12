using System.Text;
using System.Runtime.InteropServices;

namespace PdfGen;

/// <summary>The twelve built-in faces. Values match the C ABI font codes.</summary>
public enum PdfFont
{
    Helvetica = 0,
    HelveticaBold = 1,
    Courier = 2,
    CourierBold = 3,
    HelveticaOblique = 4,
    HelveticaBoldOblique = 5,
    CourierOblique = 6,
    CourierBoldOblique = 7,
    TimesRoman = 8,
    TimesBold = 9,
    TimesItalic = 10,
    TimesBoldItalic = 11,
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

/// <summary>The PDF/A levels of <see cref="PdfDocument.SetPdfa"/>. Values match the C ABI <c>PDFGEN_PDFA_*</c> ids.</summary>
public enum PdfaLevel
{
    /// <summary>An ordinary PDF 2.0 file (the default).</summary>
    Off = 0,
    /// <summary>PDF/A-4 (ISO 19005-4), base level.</summary>
    A4 = 4,
}

/// <summary>The PDF/UA levels of <see cref="PdfDocument.SetPdfUa"/>. Values match the C ABI <c>PDFGEN_PDFUA_*</c> ids.</summary>
public enum PdfUaLevel
{
    /// <summary>An ordinary PDF 2.0 file (the default).</summary>
    Off = 0,
    /// <summary>PDF/UA-2 (ISO 14289-2), a tagged file.</summary>
    Ua2 = 2,
}

/// <summary>The annotation kinds of <see cref="PdfDocument.AnnotateLast"/>. Values match the C ABI <c>PDFGEN_ANNOT_*</c> ids.</summary>
public enum PdfAnnotKind
{
    /// <summary>A yellow highlight over each line of a text block.</summary>
    Highlight = 0,
    /// <summary>A red line under each line of a text block.</summary>
    Underline = 1,
    /// <summary>A red line through each line of a text block.</summary>
    StrikeOut = 2,
    /// <summary>A sticky note in the left margin, on a text, image or SVG block.</summary>
    Note = 3,
}

/// <summary>What a push button does when pressed. Values match the C ABI <c>PDFGEN_BUTTON_*</c> ids.</summary>
public enum PdfButtonAction
{
    /// <summary>Nothing; the target must be null.</summary>
    None = 0,
    /// <summary>Submits the form to the URL in the target (required).</summary>
    Submit = 1,
    /// <summary>Resets the form fields; the target must be null.</summary>
    Reset = 2,
    /// <summary>Opens the URI in the target (required).</summary>
    Uri = 3,
}

/// <summary>
/// What the form field methods of <see cref="PdfDocument"/> share. <see cref="Multiline"/> applies to text fields
/// only and <see cref="MultiSelect"/> to list boxes only: another field with either set throws
/// <see cref="PdfException"/> (code -3).
/// </summary>
public sealed record PdfFieldOptions
{
    /// <summary>The viewer must have the field filled in.</summary>
    public bool Required { get; init; }
    /// <summary>The viewer does not let the user change the field.</summary>
    public bool ReadOnly { get; init; }
    /// <summary>A text field takes several lines.</summary>
    public bool Multiline { get; init; }
    /// <summary>A list box lets the user select several choices.</summary>
    public bool MultiSelect { get; init; }
    /// <summary>A description for assistive technology, 1 to 256 bytes; null for none. PDF/UA mode needs one.</summary>
    public string? Tooltip { get; init; }

    internal int Flags => (Required ? 1 : 0) | (ReadOnly ? 2 : 0) | (Multiline ? 4 : 0) | (MultiSelect ? 8 : 0);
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

/// <summary>The page size and margins, in points (1/72 inch), as <see cref="PdfDocument.GetPage"/> reads them.</summary>
public sealed record PdfPageSetup(float Width, float Height, float MarginTop, float MarginRight, float MarginBottom, float MarginLeft);

/// <summary>
/// The font and size of a band, as <see cref="PdfDocument.GetPageBandStyle"/> reads them. <see cref="Font"/> is the
/// same kind of object <see cref="PdfDocument.SetPageBandStyle(PdfBand, PdfFont, float)"/> and
/// <see cref="PdfDocument.SetPageBandStyle(PdfBand, PdfCustomFont, float)"/> take: a <see cref="PdfFont"/> for a
/// built-in face, or the very <see cref="PdfCustomFont"/> object <see cref="PdfDocument.AddFont"/> returned.
/// </summary>
/// <param name="Font">A boxed <see cref="PdfFont"/> or a <see cref="PdfCustomFont"/>.</param>
/// <param name="Size">The size in points.</param>
public sealed record PdfBandStyle(object Font, float Size);

/// <summary>The numbering of <see cref="PdfDocument.SetPageNumbering"/>, as <see cref="PdfDocument.GetPageNumbering"/> reads it.</summary>
/// <param name="FirstPageNumber">The number <c>{page}</c> shows on the first page.</param>
/// <param name="SkipFirstPage">The first page has no header and footer.</param>
public sealed record PdfPageNumbering(uint FirstPageNumber, bool SkipFirstPage);

/// <summary>
/// The encryption of <see cref="PdfDocument.SetEncryption"/>, as <see cref="PdfDocument.GetEncryption"/> reads it. The
/// passwords are not part of it: the library never hands a password back.
/// </summary>
/// <param name="Enabled">Whether <see cref="PdfDocument.Render"/> encrypts the file (AES-256).</param>
/// <param name="Permissions">The rights as they were passed to <see cref="PdfDocument.SetEncryption"/>, including <see cref="PdfPermissions.Accessibility"/> only if it was passed; <see cref="PdfPermissions.None"/> when encryption is off.</param>
public sealed record PdfEncryptionInfo(bool Enabled, PdfPermissions Permissions);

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
    /// Copies the text a reader returned and releases its buffer with the length the call returned (which counts the
    /// NUL after the text), once. A null pointer is a value that is not set: null, and nothing to release. Call it
    /// only after the call succeeded; after an error the out values were not written.
    /// </summary>
    internal static string? TakeText(IntPtr data, UIntPtr len)
    {
        if (data == IntPtr.Zero) return null;
        try { return Marshal.PtrToStringUTF8(data, checked((int)len) - 1); }
        finally { Native.pdfgen_buffer_free(data, len); }
    }

    /// <summary>
    /// Rejects a string the C side would read only up to its first NUL. The other wrappers refuse it too: a
    /// silent cut would drop the rest of the text from the report.
    /// </summary>
    internal static string NoNul(string s, string paramName) =>
        s.Contains('\0') ? throw new ArgumentException("string contains a NUL character", paramName) : s;

    /// <summary>
    /// Runs <paramref name="use"/> with NUL-terminated UTF-8 copies of <paramref name="cells"/>. The list is read once,
    /// into an array, so what is checked, what is copied and the count passed on are the same cells even if the
    /// caller's list changes meanwhile.
    /// </summary>
    internal static int WithUtf8(IReadOnlyList<string> cells, Func<IntPtr[], int> use)
    {
        ArgumentNullException.ThrowIfNull(cells);
        var items = cells.ToArray();
        foreach (var c in items)
            NoNul(c ?? throw new ArgumentNullException(nameof(cells)), nameof(cells));
        var ptrs = new IntPtr[items.Length];
        try
        {
            for (int i = 0; i < ptrs.Length; i++)
                ptrs[i] = Marshal.StringToCoTaskMemUTF8(items[i]);
            return use(ptrs);
        }
        finally
        {
            foreach (var p in ptrs) if (p != IntPtr.Zero) Marshal.FreeCoTaskMem(p);
        }
    }

    /// <summary>Runs <paramref name="use"/> with NUL-terminated UTF-8 copies of <paramref name="strings"/>; a null entry stays a null pointer.</summary>
    internal static int WithOptionalUtf8(string?[] strings, Func<IntPtr[], int> use)
    {
        foreach (var s in strings)
            if (s is not null) NoNul(s, "string");
        var ptrs = new IntPtr[strings.Length];
        try
        {
            for (int i = 0; i < ptrs.Length; i++)
                ptrs[i] = strings[i] is null ? IntPtr.Zero : Marshal.StringToCoTaskMemUTF8(strings[i]);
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
    // The fonts AddFont handed out by code, so a reader that returns a code gives back the same object.
    private readonly Dictionary<int, PdfCustomFont> _fonts = new();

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
    /// Sets a limit of this document, up to its ceiling. Call it before <see cref="AddFont"/> and
    /// <see cref="AddPng"/>: the font limits and the content-bytes limit apply when a font is added, and the
    /// content-bytes limit when a PNG is added; pages, columns and content bytes apply when the document is
    /// rendered, where exceeding one makes <see cref="Render"/> throw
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
    /// Sets one document property, or clears it when <paramref name="value"/> is <c>null</c> or empty;
    /// <see cref="GetMetadata"/> reads it back. Set properties before <see cref="Render"/>; a document that sets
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
    /// Sets the PDF/A level <see cref="Render"/> conforms to: <see cref="PdfaLevel.Off"/> (the default) or
    /// <see cref="PdfaLevel.A4"/>. A PDF/A file has an XMP stream with the PDF/A identification (even with no
    /// metadata), no Info dictionary (the dates are in the XMP), an sRGB output intent and the Print flag on link
    /// annotations, and it embeds every font. The four built-in faces are not embedded, so every piece of text
    /// needs a font from <see cref="AddFont"/> and a table needs <see cref="AddTable(PdfTable, PdfCustomFont)"/>.
    /// <see cref="Render"/> throws <see cref="PdfException"/> (code -4) with a message naming the block (its
    /// zero-based position among the blocks added, and its kind) or the band for text or a table in a built-in
    /// face, a header or footer with text in a built-in face, an SVG with text, or a character the added font has
    /// no glyph for (this includes the digits of <c>{page}</c>). Set the language with
    /// <see cref="SetMetadata"/> too: PDF/A-4 recommends it. A level other than <c>Off</c> or <c>A4</c> throws
    /// <see cref="PdfException"/> (code -3) and keeps the old level.
    /// </summary>
    public PdfDocument SetPdfa(PdfaLevel level)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_pdfa(Handle, (int)level));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the PDF/UA level <see cref="Render"/> conforms to: <see cref="PdfUaLevel.Off"/> (the default) or
    /// <see cref="PdfUaLevel.Ua2"/>. A PDF/UA-2 file is tagged: it has a structure tree, marked content, the
    /// document title and language, and the PDF/UA identification in the XMP. <see cref="Render"/> throws
    /// <see cref="PdfException"/> (code -4) with a message naming the block (its zero-based position among the
    /// blocks added, and its kind) for text, a table, or a header or footer in a built-in face (use a font from
    /// <see cref="AddFont"/>), a missing title or language (<see cref="SetMetadata"/> with
    /// <see cref="PdfMetadataField.Title"/> and <see cref="PdfMetadataField.Language"/>), an image or SVG with
    /// neither alternative text (<see cref="AltLast"/>) nor <see cref="ArtifactLast"/>, a heading level that skips
    /// (the first heading is level 1), or a link on an image with no alternative text. The roles of
    /// <see cref="HeadingLast"/>, <see cref="AltLast"/> and <see cref="ArtifactLast"/> are accepted whether or not
    /// PDF/UA is on, and ignored when it is off. It combines with <see cref="SetPdfa"/>. A level other than
    /// <c>Off</c> or <c>Ua2</c> throws <see cref="PdfException"/> (code -3) and keeps the old level.
    /// </summary>
    public PdfDocument SetPdfUa(PdfUaLevel level)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_pdfua(Handle, (int)level));
            GC.KeepAlive(this);
        }
        return this;
    }

    private const int EncryptOff = 0;
    private const int EncryptAes256 = 1;

    /// <summary>
    /// Makes <see cref="Render"/> encrypt the file with AES-256 (the standard security handler of ISO 32000-2,
    /// revision 6): every string and stream is encrypted, and each render draws a new key, new salts and new IVs
    /// from the operating system, so two renders of one document differ. A document that never calls this, or
    /// calls <see cref="ClearEncryption"/>, renders unencrypted exactly as before. The last call wins.
    /// <paramref name="userPassword"/> opens the file with the rights of <paramref name="permissions"/>; <c>null</c>
    /// and the empty string are the same, the empty password, which anyone can use (the restrictions still apply).
    /// <paramref name="ownerPassword"/> opens the file with every right; <c>null</c> and the empty string are the
    /// same, and mean the same password as the user password.
    /// <para>
    /// <paramref name="permissions"/> is a request: a reader may ignore it (some decrypt or draw the file whatever
    /// it says), so the password is the protection, not the flags. <see cref="PdfPermissions.Accessibility"/> has no
    /// effect: PDF 2.0 deprecates that right and requires a writer to grant it, so the file always does, with or
    /// without the flag. The permissions are restricted when any of the other seven flags is missing.
    /// </para>
    /// <para>
    /// A password is UTF-8 of at most 127 bytes (bytes, not characters), used as it is. SASLprep (RFC 4013, which
    /// ISO 32000-2 asks for) is not implemented: a password that is not in NFC form, or that a reader maps
    /// differently, will not open there. Use printable ASCII for a password that must open everywhere.
    /// </para>
    /// <para>
    /// A configuration that would not protect the file throws <see cref="PdfException"/> (code -4): an empty user
    /// password with unrestricted permissions (nothing is protected); restricted permissions when the owner password
    /// is empty or equal to the user password (whoever can open the file could lift the restrictions, and a reader
    /// that tries the owner password first gives whoever knows it every right); and a password with a control
    /// character (C0, DEL or C1). An empty user password with a different owner password and restricted permissions
    /// is valid: anyone can open the file, and only the owner password lifts the restrictions. A password over 127
    /// bytes, or permissions outside <c>None</c> to <c>All</c> (a bit that is not a <see cref="PdfPermissions"/>
    /// flag), throws <see cref="PdfException"/> (code -3). Each refusal keeps the settings the document had. A
    /// password containing a NUL character, or an unpaired surrogate (which the UTF-8 conversion would turn into
    /// another character), throws <see cref="ArgumentException"/> before anything reaches the native library: a NUL
    /// would end the password early, and either would set a different password from the one given.
    /// </para>
    /// <para>
    /// <see cref="Render"/> throws <see cref="PdfException"/> (code -4) for a document in PDF/A mode
    /// (<see cref="SetPdfa"/>; PDF/A forbids encryption). PDF/UA mode (<see cref="SetPdfUa"/>) combines with
    /// encryption.
    /// </para>
    /// </summary>
    public PdfDocument SetEncryption(string? userPassword, string? ownerPassword, PdfPermissions permissions = PdfPermissions.All)
    {
        CheckPassword(userPassword, nameof(userPassword));
        CheckPassword(ownerPassword, nameof(ownerPassword));
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { userPassword, ownerPassword },
                p => Native.pdfgen_doc_set_encryption(h, EncryptAes256, p[0], p[1], (int)permissions)));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Switches encryption off again after <see cref="SetEncryption"/>: <see cref="Render"/> writes the file in the
    /// clear, the same bytes as a document that never set it. It does nothing on a document that has none.
    /// </summary>
    public PdfDocument ClearEncryption()
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_encryption(Handle, EncryptOff, IntPtr.Zero, IntPtr.Zero, 0));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Rejects a password the C side would not read as given: a NUL ends a C string, and the UTF-8 conversion turns
    /// an unpaired surrogate into U+FFFD, so either would set another password than the one the caller meant. The
    /// message does not hold the password.
    /// </summary>
    private static void CheckPassword(string? password, string paramName)
    {
        if (password is null) return;
        Interop.NoNul(password, paramName);
        try { StrictUtf8.GetByteCount(password); }
        catch (EncoderFallbackException e) { throw new ArgumentException("password must not contain an unpaired surrogate", paramName, e); }
    }

    /// <summary>
    /// Sets the text of one header or footer slot, or clears it when <paramref name="text"/> is <c>null</c> or
    /// empty. A text is at most 1024 bytes of UTF-8, has no control character except TAB (drawn as a space), and
    /// may hold <c>{page}</c> (the page number), <c>{pages}</c> (the number of the last page), <c>{{</c> and
    /// <c>}}</c> (a literal brace); any other brace is rejected. <see cref="GetPageText"/> reads it back. A document whose slots are
    /// all empty renders as before; <see cref="Render"/> throws <see cref="PdfException"/> if the slots of a band
    /// overlap on some page or one is wider than the text width (495 pt by default). An unknown slot or a rejected text throws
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
    /// Sets the page size and the margins, in points (1/72 inch). The default is A4, 595 x 842, with 50 pt
    /// margins on every side. <paramref name="width"/> and <paramref name="height"/> are 72 to 14400; a margin is
    /// finite and at least 0; the text area (the page less its margins) must stay at least 36 pt wide and 36 pt
    /// tall. Call it before <see cref="AddHtml(string, bool)"/>: HTML tables are sized to the text width
    /// when the HTML is added. Every page carries <c>/MediaBox [0 0 width height]</c>; a document that never calls
    /// this renders as before. A value outside these ranges (or NaN) throws <see cref="PdfException"/> (code -3)
    /// and keeps the old page.
    /// </summary>
    public PdfDocument SetPage(
        float width, float height, float marginTop, float marginRight, float marginBottom, float marginLeft)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_set_page(
                Handle, width, height, marginTop, marginRight, marginBottom, marginLeft));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Sets the creation date (<c>/CreationDate</c>, <c>xmp:CreateDate</c>), or clears it when
    /// <paramref name="value"/> is <c>null</c>. The date is written with its own offset (<c>Z</c> for a zero
    /// offset) and fractional seconds are truncated, not rounded. <see cref="GetCreated"/> reads it back; set it
    /// before <see cref="Render"/>.
    /// </summary>
    public PdfDocument SetCreated(DateTimeOffset? value) =>
        SetMetadata(PdfMetadataField.Created, FormatDate(value));

    /// <summary>
    /// Sets the modification date (<c>/ModDate</c>, <c>xmp:ModifyDate</c>), or clears it when
    /// <paramref name="value"/> is <c>null</c>. The date is written with its own offset (<c>Z</c> for a zero
    /// offset) and fractional seconds are truncated, not rounded. <see cref="GetModified"/> reads it back; set it
    /// before <see cref="Render"/>.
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
    /// Makes the most recently added text, image or SVG block a link to an external address. The URI is 1 to 2048
    /// printable ASCII bytes with scheme http, https or mailto. Throws <see cref="PdfException"/> (code -3) and
    /// changes nothing if the URI is rejected, there is no such block or it is already a link. A null URI throws
    /// <see cref="ArgumentNullException"/>; a URI containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument LinkLastToUri(string uri) => LinkLast(0, uri, nameof(uri));

    /// <summary>
    /// Makes the most recently added text, image or SVG block a link to an anchor of this document, added before or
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
    /// Makes the most recently added text block a heading of level 1 to 6 (a text block is a paragraph by default).
    /// A level outside 1 to 6, no block, a last block that is not text, or one that already has a role throws
    /// <see cref="PdfException"/> (code -3) whose message says why; the document is unchanged.
    /// </summary>
    public PdfDocument HeadingLast(int level)
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_heading_last(Handle, level));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8 without control
    /// characters other than TAB, LF and CR. A rejected text, no block, a last block that is not an image or an SVG,
    /// or one that already has a role throws <see cref="PdfException"/> (code -3) whose message says why; the
    /// document is unchanged. A null text throws <see cref="ArgumentNullException"/>; a text containing NUL throws
    /// <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument AltLast(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        Interop.NoNul(text, nameof(text));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(text);
            try { Interop.Check(Native.pdfgen_doc_alt_last(h, p)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by assistive
    /// technology. No block, a last block that is not an image, an SVG or text, or one that already has a role throws
    /// <see cref="PdfException"/> (code -3) whose message says why; the document is unchanged.
    /// </summary>
    public PdfDocument ArtifactLast()
    {
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_artifact_last(Handle));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Annotates the most recently added block with <paramref name="contents"/>, 1 to 4096 bytes of text. Highlight,
    /// underline and strike-out mark every line of a text block; a note goes on a text, image or SVG block. A block
    /// carries at most one annotation of each kind and may also be a link. An unknown kind, a rejected text, no
    /// block, a last block the kind does not apply to or a repeated kind throws <see cref="PdfException"/> (code -3)
    /// whose message says why; the document is unchanged. A null text throws <see cref="ArgumentNullException"/>; a
    /// text containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public PdfDocument AnnotateLast(PdfAnnotKind kind, string contents)
    {
        ArgumentNullException.ThrowIfNull(contents);
        Interop.NoNul(contents, nameof(contents));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(contents);
            try { Interop.Check(Native.pdfgen_doc_annotate_last(h, (int)kind, p)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a text field holding <paramref name="value"/> (null: empty) as a block at the left margin, <paramref name="width"/>
    /// by <paramref name="height"/> points (8 to 495 by 8 to 700). The field rules (the name: 1 to 128 printable
    /// ASCII bytes without '.', unique in the document; sizes; value; tooltip) are checked by <see cref="Render"/>,
    /// which throws <see cref="PdfException"/> (code -4) naming the block. A size that is not finite and above 0 or
    /// an unknown flag throws <see cref="PdfException"/> (code -3) at once. A null name throws
    /// <see cref="ArgumentNullException"/>; a string containing NUL throws <see cref="ArgumentException"/>. PDF/UA
    /// mode needs a tooltip and refuses text fields; PDF/A mode refuses every field.
    /// </summary>
    public PdfDocument AddTextField(string name, string? value = null, float width = 200f, float height = 20f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, value, options.Tooltip },
                p => Native.pdfgen_doc_add_text_field(h, p[0], p[1], width, height, options.Flags, p[2])));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a check box as a block, a square of <paramref name="size"/> points (8 to 100), ticked if
    /// <paramref name="isChecked"/>. Errors as for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddCheckbox(string name, bool isChecked = false, float size = 14f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, options.Tooltip },
                p => Native.pdfgen_doc_add_checkbox(h, p[0], isChecked ? 1 : 0, size, options.Flags, p[1])));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds one radio button of the group <paramref name="group"/> (the field's name) as a block, a square of
    /// <paramref name="size"/> points (8 to 100), on if <paramref name="selected"/>. <paramref name="exportValue"/> is
    /// the group's value when this button is on (1 to 64 printable ASCII bytes without '/', unique in the group).
    /// Add the buttons of a group one after the other; at most one is selected. Errors as for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddRadio(string group, string exportValue, bool selected = false, float size = 14f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(group);
        ArgumentNullException.ThrowIfNull(exportValue);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { group, exportValue, options.Tooltip },
                p => Native.pdfgen_doc_add_radio(h, p[0], p[1], selected ? 1 : 0, size, options.Flags, p[2])));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a drop-down of <paramref name="choices"/> (1 to 256 strings of 1 to 256 bytes) as a block.
    /// <paramref name="selected"/> is the index of the chosen choice or null for none; a negative index throws
    /// <see cref="PdfException"/> (code -3) except -1 (none), one past the choices is reported by
    /// <see cref="Render"/> (code -4). Errors as for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddDropdown(string name, IReadOnlyList<string> choices, int? selected = null, float width = 200f, float height = 20f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, options.Tooltip },
                np => Interop.WithUtf8(choices,
                    cp => Native.pdfgen_doc_add_dropdown(h, np[0], cp, (UIntPtr)cp.Length, selected ?? -1, width, height, options.Flags, np[1]))));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a list box of <paramref name="choices"/> (1 to 256 strings of 1 to 256 bytes) as a block.
    /// <paramref name="selected"/> lists the indexes of the chosen choices (null or empty for none); a negative
    /// index throws <see cref="PdfException"/> (code -3), one past the choices is reported by <see cref="Render"/>
    /// (code -4). Several indexes need <see cref="PdfFieldOptions.MultiSelect"/>. Errors as for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddListbox(string name, IReadOnlyList<string> choices, IReadOnlyList<int>? selected = null, float width = 200f, float height = 80f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        options ??= new PdfFieldOptions();
        var sel = selected is null ? Array.Empty<int>() : selected.ToArray();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, options.Tooltip },
                np => Interop.WithUtf8(choices,
                    cp => Native.pdfgen_doc_add_listbox(h, np[0], cp, (UIntPtr)cp.Length, sel, (UIntPtr)sel.Length, width, height, options.Flags, np[1]))));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds a push button with the caption <paramref name="caption"/> as a block. <paramref name="target"/> is the
    /// URL of <see cref="PdfButtonAction.Submit"/> or the URI of <see cref="PdfButtonAction.Uri"/> (required for
    /// those) and null for <see cref="PdfButtonAction.None"/> and <see cref="PdfButtonAction.Reset"/>. Errors as
    /// for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddPushButton(string name, string caption, PdfButtonAction action = PdfButtonAction.None, string? target = null, float width = 120f, float height = 24f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(caption);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, caption, target, options.Tooltip },
                p => Native.pdfgen_doc_add_push_button(h, p[0], p[1], (int)action, p[2], width, height, options.Flags, p[3])));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds an unsigned signature field as a block. Errors as for <see cref="AddTextField"/>.
    /// </summary>
    public PdfDocument AddSignatureField(string name, float width = 200f, float height = 50f, PdfFieldOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        options ??= new PdfFieldOptions();
        lock (_gate)
        {
            var h = Handle;
            Interop.Check(Interop.WithOptionalUtf8(new[] { name, options.Tooltip },
                p => Native.pdfgen_doc_add_signature_field(h, p[0], width, height, options.Flags, p[1])));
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
        PdfCustomFont font;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_font(Handle, fontData, (UIntPtr)fontData.Length, out code));
            font = new PdfCustomFont(this, code);
            _fonts.Add(code, font);
            GC.KeepAlive(this);
        }
        return font;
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

    /// <summary>
    /// Gives a font from <see cref="AddFont"/> a name that the CSS <c>font-family</c> of <see cref="AddHtml"/> can
    /// use: 1 to 64 characters without control characters, commas, quotes or backslashes. Names compare without
    /// regard to ASCII case or to runs of white space; a regular and a bold face of one family are two names,
    /// <c>Name</c> and <c>Name Bold</c>. A bad name, a name already taken, or more than 256 names throws
    /// <see cref="PdfException"/> (code -3) and changes nothing. Throws <see cref="ArgumentException"/> if the font
    /// belongs to another document.
    /// </summary>
    public PdfDocument NameFont(string name, PdfCustomFont font)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(font);
        Interop.NoNul(name, nameof(name));
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(name);
            try { Interop.Check(Native.pdfgen_doc_name_font(h, p, font.Code)); }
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

    /// <summary>
    /// Adds a PNG, <paramref name="widthPt"/> points wide; the height follows its aspect ratio. Any colour type and
    /// bit depth is accepted. An alpha channel or a <c>tRNS</c> chunk becomes a soft mask. A file that is not a PNG
    /// the engine can read, or that would decode to more than <see cref="PdfLimit.ContentBytes"/> leaves after the
    /// image data the document already holds (refused before it is inflated), throws <see cref="PdfException"/>
    /// (code -4) and the document is unchanged; a <paramref name="widthPt"/> that is not finite and above 0 throws
    /// <see cref="PdfException"/> with code -3.
    /// </summary>
    public PdfDocument AddPng(byte[] png, float widthPt)
    {
        ArgumentNullException.ThrowIfNull(png);
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_image_png(Handle, png, (UIntPtr)png.Length, widthPt));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// Adds an SVG as vector graphics, <paramref name="widthPt"/> points wide; the height follows its aspect ratio.
    /// <paramref name="svg"/> is UTF-8 SVG text. It is parsed now: a document outside the supported subset (see the
    /// README), malformed XML or one over the limits throws <see cref="PdfException"/> (code -4) whose message has
    /// the line and the feature, and the document is unchanged. So does an SVG that would take all the SVGs of the
    /// document past a document-wide total (see the README), with the total in the message and no line. A
    /// <paramref name="widthPt"/> that is not finite and above 0 throws <see cref="PdfException"/> with code -3.
    /// </summary>
    public PdfDocument AddSvg(byte[] svg, float widthPt)
    {
        ArgumentNullException.ThrowIfNull(svg);
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_svg(Handle, svg, (UIntPtr)svg.Length, widthPt));
            GC.KeepAlive(this);
        }
        return this;
    }

    /// <summary>
    /// As <see cref="AddSvg(byte[], float)"/> for SVG text in a string, encoded as UTF-8. A string with an unpaired
    /// surrogate throws <see cref="ArgumentException"/>; null throws <see cref="ArgumentNullException"/>.
    /// </summary>
    public PdfDocument AddSvg(string svg, float widthPt)
    {
        ArgumentNullException.ThrowIfNull(svg);
        byte[] data;
        try { data = StrictUtf8.GetBytes(svg); }
        catch (EncoderFallbackException e) { throw new ArgumentException("svg must not contain an unpaired surrogate", nameof(svg), e); }
        return AddSvg(data, widthPt);
    }

    /// <summary>
    /// Parses a page or fragment of HTML and appends its blocks, in order: headings, paragraphs, lists, tables,
    /// links and the rest of the documented subset of HTML and CSS (see the README). Anything outside the subset
    /// throws <see cref="PdfException"/> (code -4) whose message names it and its line, and the document is
    /// unchanged. With <paramref name="bookmarks"/> each heading <c>h1</c> to <c>h6</c> also gets a bookmark. The
    /// page may name fonts added with <see cref="NameFont"/> in <c>font-family</c>. At most 16 MiB of UTF-8 (more
    /// throws <see cref="PdfException"/>). A string with an unpaired surrogate throws
    /// <see cref="ArgumentException"/>; null throws <see cref="ArgumentNullException"/>.
    /// </summary>
    public PdfDocument AddHtml(string html, bool bookmarks = false)
    {
        ArgumentNullException.ThrowIfNull(html);
        byte[] data;
        try { data = StrictUtf8.GetBytes(html); }
        catch (EncoderFallbackException e) { throw new ArgumentException("html must not contain an unpaired surrogate", nameof(html), e); }
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_add_html(Handle, data, (UIntPtr)data.Length, bookmarks ? 1 : 0));
            GC.KeepAlive(this);
        }
        return this;
    }

    private static readonly UTF8Encoding StrictUtf8 = new(false, true);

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

    /// <summary>
    /// Copies the table into the document, set in <paramref name="font"/> (from <see cref="AddFont"/>) for the
    /// header and the body; the caller still owns <paramref name="table"/>. Widths come from the font's advances.
    /// An added font is one face, so the header is not bold: its grey shading marks it. Throws
    /// <see cref="ArgumentException"/> if the font belongs to another document.
    /// </summary>
    public PdfDocument AddTable(PdfTable table, PdfCustomFont font)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(font);
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        lock (_gate)
        lock (table.Gate)
        {
            Interop.Check(Native.pdfgen_doc_add_table_with_font(Handle, table.Handle, font.Code));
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

    /// <summary>
    /// The page size and the margins in points, as <see cref="SetPage"/> set them: A4, 595 x 842 with 50 pt margins
    /// on every side until changed.
    /// </summary>
    public PdfPageSetup GetPage()
    {
        float width, height, top, right, bottom, left;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_page(Handle, out width, out height, out top, out right, out bottom, out left));
            GC.KeepAlive(this);
        }
        return new PdfPageSetup(width, height, top, right, bottom, left);
    }

    /// <summary>
    /// One document property as <see cref="SetMetadata"/> stored it, or <c>null</c> when it is not set (never set, or
    /// cleared). A text field comes back exactly as set. <see cref="PdfMetadataField.Created"/> and
    /// <see cref="PdfMetadataField.Modified"/> come back in the ISO form <c>YYYY-MM-DDTHH:MM:SS</c> followed by
    /// <c>Z</c> or <c>+HH:MM</c> / <c>-HH:MM</c>, with <c>+00:00</c> as <c>Z</c>; <see cref="GetCreated"/> and
    /// <see cref="GetModified"/> return them as <see cref="DateTimeOffset"/>. An unknown field throws
    /// <see cref="PdfException"/> (code -3).
    /// </summary>
    public string? GetMetadata(PdfMetadataField field)
    {
        IntPtr data;
        UIntPtr len;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_metadata(Handle, (int)field, out data, out len));
            GC.KeepAlive(this);
        }
        return Interop.TakeText(data, len);
    }

    /// <summary>
    /// The creation date, with the offset it was set with (not converted to UTC), or <c>null</c> when it is not set.
    /// A date set as text with <see cref="SetMetadata"/> that a <see cref="DateTimeOffset"/> cannot hold (an offset
    /// beyond +-14:00, or an instant outside the years 1 to 9999 in UTC) throws <see cref="FormatException"/>;
    /// <see cref="GetMetadata"/> returns its text.
    /// </summary>
    public DateTimeOffset? GetCreated() => GetDate(PdfMetadataField.Created);

    /// <summary>The modification date, as <see cref="GetCreated"/> reads the creation date.</summary>
    public DateTimeOffset? GetModified() => GetDate(PdfMetadataField.Modified);

    private DateTimeOffset? GetDate(PdfMetadataField field)
    {
        if (GetMetadata(field) is not { } text) return null;
        // K reads both Z and an offset such as +08:00, and keeps the offset.
        if (!DateTimeOffset.TryParseExact(text, "yyyy-MM-dd'T'HH:mm:ssK", System.Globalization.CultureInfo.InvariantCulture,
                System.Globalization.DateTimeStyles.None, out var date))
            throw new FormatException($"the {field} date \"{text}\" cannot be held by a DateTimeOffset; GetMetadata returns its text");
        return date;
    }

    /// <summary>
    /// The text of one header or footer slot as <see cref="SetPageText"/> set it, with <c>{page}</c>, <c>{pages}</c>,
    /// <c>{{</c> and <c>}}</c> as written, not expanded; <c>null</c> when the slot has no text. An unknown slot throws
    /// <see cref="PdfException"/> (code -3).
    /// </summary>
    public string? GetPageText(PdfPageSlot slot)
    {
        IntPtr data;
        UIntPtr len;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_page_text(Handle, (int)slot, out data, out len));
            GC.KeepAlive(this);
        }
        return Interop.TakeText(data, len);
    }

    /// <summary>
    /// The font and size of a band (Helvetica, 9 pt until changed), as <see cref="SetPageBandStyle(PdfBand, PdfFont, float)"/>
    /// or <see cref="SetPageBandStyle(PdfBand, PdfCustomFont, float)"/> set them: <see cref="PdfBandStyle.Font"/> is a
    /// <see cref="PdfFont"/> or the <see cref="PdfCustomFont"/> object <see cref="AddFont"/> returned. An unknown band
    /// throws <see cref="PdfException"/> (code -3).
    /// </summary>
    public PdfBandStyle GetPageBandStyle(PdfBand band)
    {
        int code;
        float size;
        object font;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_page_band_style(Handle, (int)band, out code, out size));
            // Only AddFont makes a code above the built-in ones, and it keeps the object.
            font = _fonts.TryGetValue(code, out var custom) ? custom : (PdfFont)code;
            GC.KeepAlive(this);
        }
        return new PdfBandStyle(font, size);
    }

    /// <summary>The numbering of <see cref="SetPageNumbering"/>: the number <c>{page}</c> shows on the first page (1 until changed) and whether the first page has no header and footer.</summary>
    public PdfPageNumbering GetPageNumbering()
    {
        uint first;
        int skip;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_page_numbering(Handle, out first, out skip));
            GC.KeepAlive(this);
        }
        return new PdfPageNumbering(first, skip != 0);
    }

    /// <summary>The PDF/A level of <see cref="SetPdfa"/>; <see cref="PdfaLevel.Off"/> until changed.</summary>
    public PdfaLevel GetPdfa()
    {
        int level;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_pdfa(Handle, out level));
            GC.KeepAlive(this);
        }
        return (PdfaLevel)level;
    }

    /// <summary>The PDF/UA level of <see cref="SetPdfUa"/>; <see cref="PdfUaLevel.Off"/> until changed.</summary>
    public PdfUaLevel GetPdfUa()
    {
        int level;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_pdfua(Handle, out level));
            GC.KeepAlive(this);
        }
        return (PdfUaLevel)level;
    }

    /// <summary>
    /// Whether <see cref="Render"/> encrypts the file and with which rights, as <see cref="SetEncryption"/> and
    /// <see cref="ClearEncryption"/> left them. A refused <see cref="SetEncryption"/> leaves the previous state
    /// readable. <see cref="PdfEncryptionInfo.Permissions"/> is <see cref="PdfPermissions.None"/> when encryption is off.
    /// The passwords can not be read back.
    /// </summary>
    public PdfEncryptionInfo GetEncryption()
    {
        int level, permissions;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_get_encryption(Handle, out level, out permissions));
            GC.KeepAlive(this);
        }
        return new PdfEncryptionInfo(level != EncryptOff, (PdfPermissions)permissions);
    }

    /// <summary>
    /// The PostScript name of a built-in face: <c>Helvetica</c>, <c>Helvetica-Bold</c>, <c>Courier</c> or
    /// <c>Courier-Bold</c>. A value that is not one of the four throws <see cref="PdfException"/> (code -3).
    /// </summary>
    public string GetFontName(PdfFont font) => FontName((int)font);

    /// <summary>
    /// The PostScript name of a font from <see cref="AddFont"/>: the name its file declares, cut to the characters
    /// <c>A-Z a-z 0-9 _ -</c> and 40 of them, or <c>Embedded</c> if none is left. Throws
    /// <see cref="ArgumentException"/> if the font belongs to another document.
    /// </summary>
    public string GetFontName(PdfCustomFont font)
    {
        ArgumentNullException.ThrowIfNull(font);
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        return FontName(font.Code);
    }

    private string FontName(int font)
    {
        IntPtr data;
        UIntPtr len;
        lock (_gate)
        {
            Interop.Check(Native.pdfgen_doc_font_name(Handle, font, out data, out len));
            GC.KeepAlive(this);
        }
        // A font always has a name: the value is never unset.
        return Interop.TakeText(data, len)!;
    }

    /// <summary>
    /// The width in points of <paramref name="text"/> on one line in a built-in face at <paramref name="size"/>
    /// (finite and above 0), the sum of the advance widths times size / 1000. There is no kerning and no wrapping: a
    /// newline is one more character, so measure a paragraph line by line. A character the face cannot write, which
    /// is every one outside printable ASCII and U+00A0 to U+00FF (control characters, the euro sign, curly quotes,
    /// Cyrillic, CJK, emoji), is measured as <c>?</c>, once per character, as <see cref="AddText(string, PdfFont, float)"/>
    /// draws it. The empty string is 0. A size that is not finite and above 0, a value of <paramref name="font"/>
    /// that is not a face, or a width that is not finite throws <see cref="PdfException"/> (code -3). A null text
    /// throws <see cref="ArgumentNullException"/>; a text containing NUL throws <see cref="ArgumentException"/>.
    /// </summary>
    public float TextWidth(string text, PdfFont font = PdfFont.Helvetica, float size = 12f) =>
        MeasureText(text, (int)font, size);

    /// <summary>
    /// As <see cref="TextWidth(string, PdfFont, float)"/> in a font from <see cref="AddFont"/>: each character counts
    /// as its glyph's advance, a character the font has no glyph for as the advance of glyph 0 (what
    /// <see cref="AddText(string, PdfCustomFont, float)"/> draws), and none for less than 1/1000 em. Throws
    /// <see cref="ArgumentException"/> if the font belongs to another document.
    /// </summary>
    public float TextWidth(string text, PdfCustomFont font, float size = 12f)
    {
        ArgumentNullException.ThrowIfNull(font);
        if (!ReferenceEquals(font.Owner, this))
            throw new ArgumentException("font belongs to another document", nameof(font));
        return MeasureText(text, font.Code, size);
    }

    private float MeasureText(string text, int font, float size)
    {
        ArgumentNullException.ThrowIfNull(text);
        Interop.NoNul(text, nameof(text));
        float width;
        lock (_gate)
        {
            var h = Handle;
            var p = Marshal.StringToCoTaskMemUTF8(text);
            try { Interop.Check(Native.pdfgen_doc_text_width(h, p, font, size, out width)); }
            finally { Marshal.FreeCoTaskMem(p); }
            GC.KeepAlive(this);
        }
        return width;
    }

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
