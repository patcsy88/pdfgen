using System.Reflection;
using System.Runtime.InteropServices;

namespace PdfGen;

/// <summary>Raw P/Invoke declarations for the pdfgen_ffi C ABI. Use <see cref="PdfDocument"/> instead.</summary>
internal static partial class Native
{
    // Loaded by Resolve: libpdfgen_ffi.so / libpdfgen_ffi.dylib / pdfgen_ffi.dll from the directory of this assembly.
    private const string Lib = "pdfgen_ffi";

    // DefaultDllImportSearchPaths(AssemblyDirectory) only puts the assembly directory first: when the library is not
    // there the runtime goes on to the OS loader (LD_LIBRARY_PATH; PATH and the current directory on Windows), where
    // a planted library of the same name would be loaded and run. Loading an absolute path leaves nothing to search,
    // and a missing file throws DllNotFoundException. The static constructor makes this run before the first call.
    static Native() => NativeLibrary.SetDllImportResolver(typeof(Native).Assembly, Resolve);

    private static IntPtr Resolve(string name, Assembly assembly, DllImportSearchPath? searchPath)
    {
        if (name != Lib)
        {
            return IntPtr.Zero;
        }
        var file = OperatingSystem.IsWindows() ? "pdfgen_ffi.dll" : OperatingSystem.IsMacOS() ? "libpdfgen_ffi.dylib" : "libpdfgen_ffi.so";
        // Location is empty when the assembly is bundled into a single file; its native files sit beside the host.
        var dir = assembly.Location.Length > 0 ? Path.GetDirectoryName(assembly.Location)! : AppContext.BaseDirectory;
        return NativeLibrary.Load(Path.Combine(dir, file));
    }

    internal const int Ok = 0;

    // The C ABI is cdecl; 32-bit Windows would otherwise default to stdcall and corrupt the stack.
    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern IntPtr pdfgen_last_error();
    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern IntPtr pdfgen_version();

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern IntPtr pdfgen_doc_new();
    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern void pdfgen_doc_free(IntPtr doc);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_text(IntPtr doc, IntPtr utf8Text, int font, float size);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_font(IntPtr doc, byte[] data, UIntPtr len, out int outFont);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_limit(IntPtr doc, int limit, UIntPtr value);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_limit(IntPtr doc, int limit, out UIntPtr outValue);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_metadata(IntPtr doc, int field, IntPtr utf8Value);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_page_text(IntPtr doc, int slot, IntPtr utf8Text);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_page_band_style(IntPtr doc, int band, int font, float size);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_page_numbering(IntPtr doc, uint firstPageNumber, int skipFirstPage);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_page(
        IntPtr doc, float width, float height, float marginTop, float marginRight, float marginBottom, float marginLeft);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_add_page_break(IntPtr doc);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_add_anchor(IntPtr doc, IntPtr utf8Name);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_bookmark(IntPtr doc, IntPtr utf8Title, int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_link_last(IntPtr doc, int kind, IntPtr utf8Target);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_image_raw(
        IntPtr doc, uint width, uint height, uint channels, byte[] data, UIntPtr len, float widthPt);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_image_jpeg(IntPtr doc, byte[] data, UIntPtr len, float widthPt);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_image_png(IntPtr doc, byte[] data, UIntPtr len, float widthPt);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_svg(IntPtr doc, byte[] data, UIntPtr len, float widthPt);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_name_font(IntPtr doc, IntPtr utf8Name, int font);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_html(IntPtr doc, byte[] html, UIntPtr len, int flags);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr pdfgen_table_new(float[] widths, UIntPtr ncols, float fontSize);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern void pdfgen_table_free(IntPtr table);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_table_set_header(IntPtr table, IntPtr[] cells, UIntPtr n);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_table_add_row(IntPtr table, IntPtr[] cells, UIntPtr n);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_add_table(IntPtr doc, IntPtr table);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_table_with_font(IntPtr doc, IntPtr table, int font);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_set_pdfa(IntPtr doc, int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_set_pdfua(IntPtr doc, int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_set_encryption(IntPtr doc, int level, IntPtr utf8UserPassword, IntPtr utf8OwnerPassword, int permissions);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_heading_last(IntPtr doc, int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_alt_last(IntPtr doc, IntPtr utf8Text);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_artifact_last(IntPtr doc);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_annotate_last(IntPtr doc, int kind, IntPtr utf8Contents);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_text_field(
        IntPtr doc, IntPtr utf8Name, IntPtr utf8Value, float widthPt, float heightPt, int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_checkbox(
        IntPtr doc, IntPtr utf8Name, int isChecked, float sizePt, int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_radio(
        IntPtr doc, IntPtr utf8Group, IntPtr utf8ExportValue, int selected, float sizePt, int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_dropdown(
        IntPtr doc, IntPtr utf8Name, IntPtr[] options, UIntPtr n, int selected, float widthPt, float heightPt, int flags,
        IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_listbox(
        IntPtr doc, IntPtr utf8Name, IntPtr[] options, UIntPtr n, int[] selected, UIntPtr nSelected, float widthPt,
        float heightPt, int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_push_button(
        IntPtr doc, IntPtr utf8Name, IntPtr utf8Caption, int action, IntPtr utf8Target, float widthPt, float heightPt,
        int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_add_signature_field(
        IntPtr doc, IntPtr utf8Name, float widthPt, float heightPt, int flags, IntPtr utf8Tooltip);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_render(IntPtr doc, out IntPtr data, out UIntPtr len);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern void pdfgen_buffer_free(IntPtr data, UIntPtr len);

    // Readers. An out parameter is written only on success: after an error it is not read.
    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_page(
        IntPtr doc, out float width, out float height, out float marginTop, out float marginRight, out float marginBottom,
        out float marginLeft);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_metadata(IntPtr doc, int field, out IntPtr data, out UIntPtr len);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_page_text(IntPtr doc, int slot, out IntPtr data, out UIntPtr len);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_page_band_style(IntPtr doc, int band, out int font, out float size);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_page_numbering(IntPtr doc, out uint firstPageNumber, out int skipFirstPage);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_get_pdfa(IntPtr doc, out int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)] internal static extern int pdfgen_doc_get_pdfua(IntPtr doc, out int level);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_get_encryption(IntPtr doc, out int level, out int permissions);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_font_name(IntPtr doc, int font, out IntPtr data, out UIntPtr len);

    [DllImport(Lib, CallingConvention = CallingConvention.Cdecl)]
    internal static extern int pdfgen_doc_text_width(IntPtr doc, IntPtr utf8Text, int font, float size, out float width);
}
