namespace PdfGen;

/// <summary>
/// The rights of <see cref="PdfDocument.SetEncryption"/>, added together with <c>|</c>. Values match the C ABI
/// <c>PDFGEN_PERM_*</c> flags; each is a bit of the <c>/P</c> entry of the file (the bit number counts from 1).
/// They bind a reader that opened the file with the user password, and only if that reader honours them: they are a
/// request, not enforcement. The password is the protection. The owner password opens the file with every right.
/// The permissions are restricted when any flag but <see cref="Accessibility"/> is missing.
/// </summary>
[Flags]
public enum PdfPermissions
{
    /// <summary>No right at all: a reader that honours the flags can only open and display the file.</summary>
    None = 0,
    /// <summary>Print (<c>/P</c> bit 3).</summary>
    Print = 1,
    /// <summary>Change the content (bit 4).</summary>
    Modify = 2,
    /// <summary>Copy or extract text and graphics (bit 5).</summary>
    Copy = 4,
    /// <summary>Add or change annotations (bit 6).</summary>
    Annotate = 8,
    /// <summary>Fill in form fields (bit 9).</summary>
    FillForms = 16,
    /// <summary>
    /// Extract text for assistive technology (bit 10). It has no effect: PDF 2.0 deprecates the bit and requires a
    /// writer to set it, so the file always grants it, with or without this flag.
    /// </summary>
    Accessibility = 32,
    /// <summary>Insert, rotate or delete pages (bit 11).</summary>
    Assemble = 64,
    /// <summary>Print a faithful copy (bit 12), together with <see cref="Print"/>.</summary>
    PrintHq = 128,
    /// <summary>Every right (the default of <see cref="PdfDocument.SetEncryption"/>).</summary>
    All = 255,
}
