package io.github.patcsy88.pdfgen;

import static java.lang.foreign.ValueLayout.ADDRESS;
import static java.lang.foreign.ValueLayout.JAVA_FLOAT;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.invoke.MethodHandle;
import java.nio.file.Files;
import java.nio.file.Path;

/** Downcall handles for the pdfgen_ffi C ABI. Package-private: use the public classes instead. */
final class Native {
    static final int OK = 0;
    static final int ERR_ARG = -3;
    static final int ERR_CORE = -4;

    private static volatile Native instance;

    /** Loads the library on first use. A load failure is thrown again on every call. */
    static Native get() {
        Native n = instance;
        if (n == null) {
            synchronized (Native.class) {
                n = instance;
                if (n == null) {
                    instance = n = new Native();
                }
            }
        }
        return n;
    }

    private static Path libraryPath() {
        // No search: a directory walk from the cwd would load whatever library sits in a parent directory.
        String override = System.getenv("PDFGEN_LIB");
        if (override == null || override.isEmpty()) {
            throw new UnsatisfiedLinkError("PDFGEN_LIB is not set; set it to the path of "
                    + System.mapLibraryName("pdfgen_ffi") + " (`cargo build --release -p ffi` builds it in target/release/)");
        }
        // Absolute, so the existence check and the load name the same file whatever a JDK does with a relative path.
        return Path.of(override).toAbsolutePath().normalize();
    }

    private final SymbolLookup lib;
    private final MethodHandle lastError;
    private final MethodHandle version;
    private final MethodHandle docNew;
    private final MethodHandle docFree;
    private final MethodHandle docAddText;
    private final MethodHandle docAddFont;
    private final MethodHandle docSetLimit;
    private final MethodHandle docGetLimit;
    private final MethodHandle docSetPageText;
    private final MethodHandle docSetPageBandStyle;
    private final MethodHandle docSetPageNumbering;
    private final MethodHandle docSetPage;
    private final MethodHandle docAddAnchor;
    private final MethodHandle docAddBookmark;
    private final MethodHandle docLinkLast;
    static final int LINK_URI = 0;
    static final int LINK_ANCHOR = 1;
    private final MethodHandle docSetMetadata;
    private final MethodHandle docAddPageBreak;
    private final MethodHandle docAddImageRaw;
    private final MethodHandle docAddImageJpeg;
    private final MethodHandle docAddImagePng;
    private final MethodHandle docAddSvg;
    private final MethodHandle docNameFont;
    private final MethodHandle docAddHtml;
    static final int HTML_BOOKMARKS = 1;
    private final MethodHandle tableNew;
    private final MethodHandle tableFree;
    private final MethodHandle tableSetHeader;
    private final MethodHandle tableAddRow;
    private final MethodHandle docAddTable;
    private final MethodHandle docAddTableWithFont;
    private final MethodHandle docSetPdfa;
    static final int ENCRYPT_OFF = 0;
    static final int ENCRYPT_AES256 = 1;
    private final MethodHandle docSetEncryption;
    private final MethodHandle docSetPdfua;
    private final MethodHandle docHeadingLast;
    private final MethodHandle docAltLast;
    private final MethodHandle docArtifactLast;
    private final MethodHandle docAnnotateLast;
    private final MethodHandle docAddTextField;
    private final MethodHandle docAddCheckbox;
    private final MethodHandle docAddRadio;
    private final MethodHandle docAddDropdown;
    private final MethodHandle docAddListbox;
    private final MethodHandle docAddPushButton;
    private final MethodHandle docAddSignatureField;
    private final MethodHandle docRender;
    private final MethodHandle bufferFree;
    private final MethodHandle docGetPage;
    private final MethodHandle docGetMetadata;
    private final MethodHandle docGetPageText;
    private final MethodHandle docGetPageBandStyle;
    private final MethodHandle docGetPageNumbering;
    private final MethodHandle docGetPdfa;
    private final MethodHandle docGetPdfua;
    private final MethodHandle docGetEncryption;
    private final MethodHandle docFontName;
    private final MethodHandle docTextWidth;

    private Native() {
        Path path = libraryPath();
        if (!Files.isRegularFile(path)) {
            throw new UnsatisfiedLinkError("pdfgen native library not found at " + path
                    + "; run `cargo build --release -p ffi` or set PDFGEN_LIB");
        }
        lib = SymbolLookup.libraryLookup(path, Arena.global());
        lastError = handle("pdfgen_last_error", FunctionDescriptor.of(ADDRESS));
        version = handle("pdfgen_version", FunctionDescriptor.of(ADDRESS));
        docNew = handle("pdfgen_doc_new", FunctionDescriptor.of(ADDRESS));
        docFree = handle("pdfgen_doc_free", FunctionDescriptor.ofVoid(ADDRESS));
        docAddText = handle("pdfgen_doc_add_text",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_INT, JAVA_FLOAT));
        docAddFont = handle("pdfgen_doc_add_font",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS));
        docSetLimit = handle("pdfgen_doc_set_limit",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, JAVA_LONG));
        docGetLimit = handle("pdfgen_doc_get_limit",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS));
        docSetMetadata = handle("pdfgen_doc_set_metadata",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS));
        docSetPageText = handle("pdfgen_doc_set_page_text",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS));
        docSetPageBandStyle = handle("pdfgen_doc_set_page_band_style",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, JAVA_INT, JAVA_FLOAT));
        docSetPageNumbering = handle("pdfgen_doc_set_page_numbering",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, JAVA_INT));
        docSetPage = handle("pdfgen_doc_set_page", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, JAVA_FLOAT, JAVA_FLOAT, JAVA_FLOAT, JAVA_FLOAT, JAVA_FLOAT, JAVA_FLOAT));
        docAddAnchor = handle("pdfgen_doc_add_anchor", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS));
        docAddBookmark = handle("pdfgen_doc_add_bookmark",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_INT));
        docLinkLast = handle("pdfgen_doc_link_last",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS));
        docAddPageBreak = handle("pdfgen_doc_add_page_break", FunctionDescriptor.of(JAVA_INT, ADDRESS));
        docAddImageRaw = handle("pdfgen_doc_add_image_raw", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, JAVA_INT, JAVA_INT, JAVA_INT, ADDRESS, JAVA_LONG, JAVA_FLOAT));
        docAddImageJpeg = handle("pdfgen_doc_add_image_jpeg",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, JAVA_FLOAT));
        docAddImagePng = handle("pdfgen_doc_add_image_png",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, JAVA_FLOAT));
        docAddSvg = handle("pdfgen_doc_add_svg",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, JAVA_FLOAT));
        docNameFont = handle("pdfgen_doc_name_font", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_INT));
        docAddHtml = handle("pdfgen_doc_add_html",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, JAVA_INT));
        tableNew = handle("pdfgen_table_new", FunctionDescriptor.of(ADDRESS, ADDRESS, JAVA_LONG, JAVA_FLOAT));
        tableFree = handle("pdfgen_table_free", FunctionDescriptor.ofVoid(ADDRESS));
        tableSetHeader = handle("pdfgen_table_set_header",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG));
        tableAddRow = handle("pdfgen_table_add_row",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG));
        docAddTable = handle("pdfgen_doc_add_table", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS));
        docAddTableWithFont = handle("pdfgen_doc_add_table_with_font",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_INT));
        docSetPdfa = handle("pdfgen_doc_set_pdfa", FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT));
        docSetEncryption = handle("pdfgen_doc_set_encryption",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS, JAVA_INT));
        docSetPdfua = handle("pdfgen_doc_set_pdfua", FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT));
        docHeadingLast = handle("pdfgen_doc_heading_last", FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT));
        docAltLast = handle("pdfgen_doc_alt_last", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS));
        docArtifactLast = handle("pdfgen_doc_artifact_last", FunctionDescriptor.of(JAVA_INT, ADDRESS));
        docAnnotateLast = handle("pdfgen_doc_annotate_last",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS));
        docAddTextField = handle("pdfgen_doc_add_text_field", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_FLOAT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docAddCheckbox = handle("pdfgen_doc_add_checkbox", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, JAVA_INT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docAddRadio = handle("pdfgen_doc_add_radio", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_INT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docAddDropdown = handle("pdfgen_doc_add_dropdown", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, JAVA_INT, JAVA_FLOAT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docAddListbox = handle("pdfgen_doc_add_listbox", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS, JAVA_LONG, JAVA_FLOAT, JAVA_FLOAT, JAVA_INT,
                ADDRESS));
        docAddPushButton = handle("pdfgen_doc_add_push_button", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, JAVA_INT, ADDRESS, JAVA_FLOAT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docAddSignatureField = handle("pdfgen_doc_add_signature_field", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, JAVA_FLOAT, JAVA_FLOAT, JAVA_INT, ADDRESS));
        docRender = handle("pdfgen_doc_render", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS));
        bufferFree = handle("pdfgen_buffer_free", FunctionDescriptor.ofVoid(ADDRESS, JAVA_LONG));
        docGetPage = handle("pdfgen_doc_get_page", FunctionDescriptor.of(
                JAVA_INT, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS));
        docGetMetadata = handle("pdfgen_doc_get_metadata",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS));
        docGetPageText = handle("pdfgen_doc_get_page_text",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS));
        docGetPageBandStyle = handle("pdfgen_doc_get_page_band_style",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS));
        docGetPageNumbering = handle("pdfgen_doc_get_page_numbering",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS));
        docGetPdfa = handle("pdfgen_doc_get_pdfa", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS));
        docGetPdfua = handle("pdfgen_doc_get_pdfua", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS));
        docGetEncryption = handle("pdfgen_doc_get_encryption",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS));
        docFontName = handle("pdfgen_doc_font_name",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS));
        docTextWidth = handle("pdfgen_doc_text_width",
                FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_INT, JAVA_FLOAT, ADDRESS));
    }

    private MethodHandle handle(String name, FunctionDescriptor descriptor) {
        MemorySegment symbol = lib.find(name).orElseThrow(
                () -> new UnsatisfiedLinkError("symbol " + name + " missing from the pdfgen library"));
        return Linker.nativeLinker().downcallHandle(symbol, descriptor);
    }

    /** Always throws: Errors as they are, everything else as an unchecked exception. */
    private static RuntimeException rethrow(Throwable t) {
        if (t instanceof Error e) {
            throw e;
        }
        if (t instanceof RuntimeException e) {
            throw e;
        }
        throw new IllegalStateException(t);
    }

    private static String cString(MemorySegment p) {
        return p.equals(MemorySegment.NULL) ? "" : p.reinterpret(Long.MAX_VALUE).getString(0);
    }

    /** The calling thread's last native error message (thread-local in the library). */
    String errorMessage() {
        try {
            return cString((MemorySegment) lastError.invokeExact());
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    String versionString() {
        try {
            return cString((MemorySegment) version.invokeExact());
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    MemorySegment docNew() {
        try {
            return (MemorySegment) docNew.invokeExact();
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPageText(MemorySegment doc, int slot, MemorySegment text) {
        try {
            return (int) docSetPageText.invokeExact(doc, slot, text);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPageBandStyle(MemorySegment doc, int band, int font, float size) {
        try {
            return (int) docSetPageBandStyle.invokeExact(doc, band, font, size);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPageNumbering(MemorySegment doc, int firstPageNumber, int skipFirstPage) {
        try {
            return (int) docSetPageNumbering.invokeExact(doc, firstPageNumber, skipFirstPage);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPage(MemorySegment doc, float width, float height, float marginTop, float marginRight,
            float marginBottom, float marginLeft) {
        try {
            return (int) docSetPage.invokeExact(doc, width, height, marginTop, marginRight, marginBottom, marginLeft);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddAnchor(MemorySegment doc, MemorySegment name) {
        try {
            return (int) docAddAnchor.invokeExact(doc, name);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddBookmark(MemorySegment doc, MemorySegment title, int level) {
        try {
            return (int) docAddBookmark.invokeExact(doc, title, level);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docLinkLast(MemorySegment doc, int kind, MemorySegment target) {
        try {
            return (int) docLinkLast.invokeExact(doc, kind, target);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddFont(MemorySegment doc, MemorySegment data, long len, MemorySegment outFont) {
        try {
            return (int) docAddFont.invokeExact(doc, data, len, outFont);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetLimit(MemorySegment doc, int limit, long value) {
        try {
            return (int) docSetLimit.invokeExact(doc, limit, value);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetLimit(MemorySegment doc, int limit, MemorySegment outValue) {
        try {
            return (int) docGetLimit.invokeExact(doc, limit, outValue);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetMetadata(MemorySegment doc, int field, MemorySegment value) {
        try {
            return (int) docSetMetadata.invokeExact(doc, field, value);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    void docFree(MemorySegment doc) {
        try {
            docFree.invokeExact(doc);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddText(MemorySegment doc, MemorySegment text, int font, float size) {
        try {
            return (int) docAddText.invokeExact(doc, text, font, size);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddPageBreak(MemorySegment doc) {
        try {
            return (int) docAddPageBreak.invokeExact(doc);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddImageRaw(MemorySegment doc, int width, int height, int channels, MemorySegment data, long len,
            float widthPt) {
        try {
            return (int) docAddImageRaw.invokeExact(doc, width, height, channels, data, len, widthPt);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddImageJpeg(MemorySegment doc, MemorySegment data, long len, float widthPt) {
        try {
            return (int) docAddImageJpeg.invokeExact(doc, data, len, widthPt);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddImagePng(MemorySegment doc, MemorySegment data, long len, float widthPt) {
        try {
            return (int) docAddImagePng.invokeExact(doc, data, len, widthPt);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddSvg(MemorySegment doc, MemorySegment data, long len, float widthPt) {
        try {
            return (int) docAddSvg.invokeExact(doc, data, len, widthPt);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docNameFont(MemorySegment doc, MemorySegment name, int font) {
        try {
            return (int) docNameFont.invokeExact(doc, name, font);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddHtml(MemorySegment doc, MemorySegment html, long len, int flags) {
        try {
            return (int) docAddHtml.invokeExact(doc, html, len, flags);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    MemorySegment tableNew(MemorySegment widths, long count, float fontSize) {
        try {
            return (MemorySegment) tableNew.invokeExact(widths, count, fontSize);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    void tableFree(MemorySegment table) {
        try {
            tableFree.invokeExact(table);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int tableSetHeader(MemorySegment table, MemorySegment cells, long count) {
        try {
            return (int) tableSetHeader.invokeExact(table, cells, count);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int tableAddRow(MemorySegment table, MemorySegment cells, long count) {
        try {
            return (int) tableAddRow.invokeExact(table, cells, count);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddTable(MemorySegment doc, MemorySegment table) {
        try {
            return (int) docAddTable.invokeExact(doc, table);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddTableWithFont(MemorySegment doc, MemorySegment table, int font) {
        try {
            return (int) docAddTableWithFont.invokeExact(doc, table, font);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPdfa(MemorySegment doc, int level) {
        try {
            return (int) docSetPdfa.invokeExact(doc, level);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetEncryption(MemorySegment doc, int level, MemorySegment user, MemorySegment owner, int permissions) {
        try {
            return (int) docSetEncryption.invokeExact(doc, level, user, owner, permissions);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docSetPdfua(MemorySegment doc, int level) {
        try {
            return (int) docSetPdfua.invokeExact(doc, level);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docHeadingLast(MemorySegment doc, int level) {
        try {
            return (int) docHeadingLast.invokeExact(doc, level);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAltLast(MemorySegment doc, MemorySegment text) {
        try {
            return (int) docAltLast.invokeExact(doc, text);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docArtifactLast(MemorySegment doc) {
        try {
            return (int) docArtifactLast.invokeExact(doc);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAnnotateLast(MemorySegment doc, int kind, MemorySegment contents) {
        try {
            return (int) docAnnotateLast.invokeExact(doc, kind, contents);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddTextField(MemorySegment doc, MemorySegment name, MemorySegment value, float widthPt, float heightPt,
            int flags, MemorySegment tooltip) {
        try {
            return (int) docAddTextField.invokeExact(doc, name, value, widthPt, heightPt, flags, tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddCheckbox(MemorySegment doc, MemorySegment name, int checked, float sizePt, int flags,
            MemorySegment tooltip) {
        try {
            return (int) docAddCheckbox.invokeExact(doc, name, checked, sizePt, flags, tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddRadio(MemorySegment doc, MemorySegment group, MemorySegment exportValue, int selected, float sizePt,
            int flags, MemorySegment tooltip) {
        try {
            return (int) docAddRadio.invokeExact(doc, group, exportValue, selected, sizePt, flags, tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddDropdown(MemorySegment doc, MemorySegment name, MemorySegment options, long count, int selected,
            float widthPt, float heightPt, int flags, MemorySegment tooltip) {
        try {
            return (int) docAddDropdown.invokeExact(doc, name, options, count, selected, widthPt, heightPt, flags,
                    tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddListbox(MemorySegment doc, MemorySegment name, MemorySegment options, long count, MemorySegment selected,
            long selectedCount, float widthPt, float heightPt, int flags, MemorySegment tooltip) {
        try {
            return (int) docAddListbox.invokeExact(doc, name, options, count, selected, selectedCount, widthPt,
                    heightPt, flags, tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddPushButton(MemorySegment doc, MemorySegment name, MemorySegment caption, int action,
            MemorySegment target, float widthPt, float heightPt, int flags, MemorySegment tooltip) {
        try {
            return (int) docAddPushButton.invokeExact(doc, name, caption, action, target, widthPt, heightPt, flags,
                    tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docAddSignatureField(MemorySegment doc, MemorySegment name, float widthPt, float heightPt, int flags,
            MemorySegment tooltip) {
        try {
            return (int) docAddSignatureField.invokeExact(doc, name, widthPt, heightPt, flags, tooltip);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docRender(MemorySegment doc, MemorySegment outData, MemorySegment outLen) {
        try {
            return (int) docRender.invokeExact(doc, outData, outLen);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    void bufferFree(MemorySegment data, long len) {
        try {
            bufferFree.invokeExact(data, len);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPage(MemorySegment doc, MemorySegment outWidth, MemorySegment outHeight, MemorySegment outMarginTop,
            MemorySegment outMarginRight, MemorySegment outMarginBottom, MemorySegment outMarginLeft) {
        try {
            return (int) docGetPage.invokeExact(doc, outWidth, outHeight, outMarginTop, outMarginRight,
                    outMarginBottom, outMarginLeft);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetMetadata(MemorySegment doc, int field, MemorySegment outData, MemorySegment outLen) {
        try {
            return (int) docGetMetadata.invokeExact(doc, field, outData, outLen);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPageText(MemorySegment doc, int slot, MemorySegment outData, MemorySegment outLen) {
        try {
            return (int) docGetPageText.invokeExact(doc, slot, outData, outLen);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPageBandStyle(MemorySegment doc, int band, MemorySegment outFont, MemorySegment outSize) {
        try {
            return (int) docGetPageBandStyle.invokeExact(doc, band, outFont, outSize);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPageNumbering(MemorySegment doc, MemorySegment outFirstPageNumber, MemorySegment outSkipFirstPage) {
        try {
            return (int) docGetPageNumbering.invokeExact(doc, outFirstPageNumber, outSkipFirstPage);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPdfa(MemorySegment doc, MemorySegment outLevel) {
        try {
            return (int) docGetPdfa.invokeExact(doc, outLevel);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetPdfua(MemorySegment doc, MemorySegment outLevel) {
        try {
            return (int) docGetPdfua.invokeExact(doc, outLevel);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docGetEncryption(MemorySegment doc, MemorySegment outLevel, MemorySegment outPermissions) {
        try {
            return (int) docGetEncryption.invokeExact(doc, outLevel, outPermissions);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docFontName(MemorySegment doc, int font, MemorySegment outData, MemorySegment outLen) {
        try {
            return (int) docFontName.invokeExact(doc, font, outData, outLen);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }

    int docTextWidth(MemorySegment doc, MemorySegment text, int font, float size, MemorySegment outWidth) {
        try {
            return (int) docTextWidth.invokeExact(doc, text, font, size, outWidth);
        } catch (Throwable t) {
            throw rethrow(t);
        }
    }
}
