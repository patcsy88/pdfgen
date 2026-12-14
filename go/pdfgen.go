// Package pdfgen builds PDF reports through the pdfgen C ABI (libpdfgen_ffi) using cgo.
//
// The native library keeps its last error message per OS thread, so every call that can fail runs on a
// locked OS thread and reads the message before unlocking. Each Document and Table serialises its own
// calls, Close included, with a mutex: Close may be called from any goroutine, waits for a call in flight,
// and copying a Document or Table value shares one native handle. Building a document from several
// goroutines at once is memory-safe but leaves the order of the calls undefined; use one per goroutine.
package pdfgen

/*
#cgo linux LDFLAGS: -L${SRCDIR}/../target/release -lpdfgen_ffi
#cgo darwin LDFLAGS: -L${SRCDIR}/../target/release -lpdfgen_ffi
#include <stdint.h>
#include <stdlib.h>

// The repository has no generated header; these mirror ffi/include/pdfgen.h. Pointer parameters are declared
// without const because cgo converts Go pointer types to the non-const C type; only the passwords of
// pdfgen_doc_set_encryption keep the const of the header, which cgo accepts for a *C.char.
typedef struct PdfgenDoc PdfgenDoc;
typedef struct PdfgenTable PdfgenTable;

// Levels and permission flags of pdfgen_doc_set_encryption.
#define PDFGEN_ENCRYPT_OFF    0
#define PDFGEN_ENCRYPT_AES256 1
#define PDFGEN_PERM_PRINT         1
#define PDFGEN_PERM_MODIFY        2
#define PDFGEN_PERM_COPY          4
#define PDFGEN_PERM_ANNOTATE      8
#define PDFGEN_PERM_FILL_FORMS    16
#define PDFGEN_PERM_ACCESSIBILITY 32
#define PDFGEN_PERM_ASSEMBLE      64
#define PDFGEN_PERM_PRINT_HQ      128
#define PDFGEN_PERM_ALL           255

const char* pdfgen_last_error(void);
const char* pdfgen_version(void);
PdfgenDoc* pdfgen_doc_new(void);
void pdfgen_doc_free(PdfgenDoc* doc);
int32_t pdfgen_doc_add_text(PdfgenDoc* doc, char* text, int32_t font, float size);
int32_t pdfgen_doc_add_font(PdfgenDoc* doc, uint8_t* data, size_t len, int32_t* out_font);
int32_t pdfgen_doc_set_limit(PdfgenDoc* doc, int32_t limit, size_t value);
int32_t pdfgen_doc_set_metadata(PdfgenDoc* doc, int32_t field, char* value);
int32_t pdfgen_doc_set_page_text(PdfgenDoc* doc, int32_t slot, char* text);
int32_t pdfgen_doc_set_page_band_style(PdfgenDoc* doc, int32_t band, int32_t font, float size);
int32_t pdfgen_doc_set_page_numbering(PdfgenDoc* doc, uint32_t first_page_number, int32_t skip_first_page);
int32_t pdfgen_doc_set_page(PdfgenDoc* doc, float width, float height,
	float margin_top, float margin_right, float margin_bottom, float margin_left);
int32_t pdfgen_doc_get_limit(PdfgenDoc* doc, int32_t limit, size_t* out_value);
int32_t pdfgen_doc_add_page_break(PdfgenDoc* doc);
int32_t pdfgen_doc_add_image_raw(PdfgenDoc* doc, uint32_t width, uint32_t height, uint32_t channels,
	uint8_t* data, size_t len, float width_pt);
int32_t pdfgen_doc_add_image_jpeg(PdfgenDoc* doc, uint8_t* data, size_t len, float width_pt);
int32_t pdfgen_doc_add_image_png(PdfgenDoc* doc, uint8_t* data, size_t len, float width_pt);
int32_t pdfgen_doc_add_svg(PdfgenDoc* doc, uint8_t* data, size_t len, float width_pt);
int32_t pdfgen_doc_name_font(PdfgenDoc* doc, char* name, int32_t font);
int32_t pdfgen_doc_add_html(PdfgenDoc* doc, uint8_t* html, size_t len, int32_t flags);
PdfgenTable* pdfgen_table_new(float* widths, size_t ncols, float font_size);
void pdfgen_table_free(PdfgenTable* t);
int32_t pdfgen_table_set_header(PdfgenTable* t, char** cells, size_t n);
int32_t pdfgen_table_add_row(PdfgenTable* t, char** cells, size_t n);
int32_t pdfgen_doc_add_table(PdfgenDoc* doc, PdfgenTable* t);
int32_t pdfgen_doc_add_table_with_font(PdfgenDoc* doc, PdfgenTable* t, int32_t font);
int32_t pdfgen_doc_set_pdfa(PdfgenDoc* doc, int32_t level);
int32_t pdfgen_doc_set_pdfua(PdfgenDoc* doc, int32_t level);
int32_t pdfgen_doc_set_encryption(PdfgenDoc *doc, int32_t level, const char *user_password, const char *owner_password,
	int32_t permissions);
int32_t pdfgen_doc_heading_last(PdfgenDoc* doc, int32_t level);
int32_t pdfgen_doc_alt_last(PdfgenDoc* doc, char* text);
int32_t pdfgen_doc_artifact_last(PdfgenDoc* doc);
int32_t pdfgen_doc_annotate_last(PdfgenDoc* doc, int32_t kind, char* contents);
int32_t pdfgen_doc_add_text_field(PdfgenDoc* doc, char* name, char* value, float width_pt, float height_pt,
	int32_t flags, char* tooltip);
int32_t pdfgen_doc_add_checkbox(PdfgenDoc* doc, char* name, int32_t checked, float size_pt, int32_t flags,
	char* tooltip);
int32_t pdfgen_doc_add_radio(PdfgenDoc* doc, char* group, char* export_value, int32_t selected, float size_pt,
	int32_t flags, char* tooltip);
int32_t pdfgen_doc_add_dropdown(PdfgenDoc* doc, char* name, char** options, size_t n, int32_t selected,
	float width_pt, float height_pt, int32_t flags, char* tooltip);
int32_t pdfgen_doc_add_listbox(PdfgenDoc* doc, char* name, char** options, size_t n, int32_t* selected,
	size_t n_selected, float width_pt, float height_pt, int32_t flags, char* tooltip);
int32_t pdfgen_doc_add_push_button(PdfgenDoc* doc, char* name, char* caption, int32_t action, char* target,
	float width_pt, float height_pt, int32_t flags, char* tooltip);
int32_t pdfgen_doc_add_signature_field(PdfgenDoc* doc, char* name, float width_pt, float height_pt, int32_t flags,
	char* tooltip);
int32_t pdfgen_doc_add_anchor(PdfgenDoc* doc, char* name);
int32_t pdfgen_doc_add_bookmark(PdfgenDoc* doc, char* title, int32_t level);
int32_t pdfgen_doc_link_last(PdfgenDoc* doc, int32_t kind, char* target);
int32_t pdfgen_doc_render(PdfgenDoc* doc, uint8_t** out_data, size_t* out_len);
void pdfgen_buffer_free(uint8_t* data, size_t len);
int32_t pdfgen_doc_get_page(PdfgenDoc* doc, float* out_width, float* out_height, float* out_margin_top,
	float* out_margin_right, float* out_margin_bottom, float* out_margin_left);
int32_t pdfgen_doc_get_metadata(PdfgenDoc* doc, int32_t field, uint8_t** out_data, size_t* out_len);
int32_t pdfgen_doc_get_page_text(PdfgenDoc* doc, int32_t slot, uint8_t** out_data, size_t* out_len);
int32_t pdfgen_doc_get_page_band_style(PdfgenDoc* doc, int32_t band, int32_t* out_font, float* out_size);
int32_t pdfgen_doc_get_page_numbering(PdfgenDoc* doc, uint32_t* out_first_page_number, int32_t* out_skip_first_page);
int32_t pdfgen_doc_get_pdfa(PdfgenDoc* doc, int32_t* out_level);
int32_t pdfgen_doc_get_pdfua(PdfgenDoc* doc, int32_t* out_level);
int32_t pdfgen_doc_get_encryption(PdfgenDoc* doc, int32_t* out_level, int32_t* out_permissions);
int32_t pdfgen_doc_font_name(PdfgenDoc* doc, int32_t font, uint8_t** out_data, size_t* out_len);
int32_t pdfgen_doc_text_width(PdfgenDoc* doc, char* text, int32_t font, float size, float* out_width);
*/
import "C"

import (
	"errors"
	"fmt"
	"math"
	"os"
	"runtime"
	"strings"
	"sync"
	"time"
	"unsafe"
)

// Font selects one of the twelve built-in faces. The values match the C ABI font codes.
type Font int32

const (
	Helvetica Font = iota
	HelveticaBold
	Courier
	CourierBold
	HelveticaOblique
	HelveticaBoldOblique
	CourierOblique
	CourierBoldOblique
	TimesRoman
	TimesBold
	TimesItalic
	TimesBoldItalic
)

// Limit selects one per-document limit for Document.SetLimit and Document.GetLimit. The values match the C
// ABI limit ids.
type Limit int32

const (
	// LimitPages is the number of pages rendered: 1 to 10000, default 10000.
	LimitPages Limit = iota
	// LimitContentBytes is the document-wide total, in bytes, of the uncompressed page content, the image
	// data and the font files used: 1 to 268435456 (256 MiB), default 268435456. It applies when a font is
	// added (the font files held together must stay within it) and when the document is rendered.
	LimitContentBytes
	// LimitColumns is the number of columns of a table: 1 to 256, default 256.
	LimitColumns
	// LimitFonts is the number of fonts added with Document.AddFont: 0 to 64, default 64.
	LimitFonts
	// LimitFontFileBytes is the size of one font file: 1 to 16777216 (16 MiB), default 16777216.
	LimitFontFileBytes
)

// MetadataField selects one metadata field for Document.SetMetadata. The values match the C ABI
// PDFGEN_META_* ids.
type MetadataField int32

const (
	// MetadataTitle is the document title (text).
	MetadataTitle MetadataField = iota
	// MetadataAuthor is the author (text).
	MetadataAuthor
	// MetadataSubject is the subject, a short description (text).
	MetadataSubject
	// MetadataKeywords is the keywords as one string (text).
	MetadataKeywords
	// MetadataCreator is the tool that made the source of the document (text).
	MetadataCreator
	// MetadataProducer is the library that wrote the PDF (text). It is not filled in by default.
	MetadataProducer
	// MetadataLanguage is the document language, a BCP 47 tag such as "en" or "en-GB" (shape checked only,
	// 35 characters at most).
	MetadataLanguage
	// MetadataCreated is the creation date, an ISO 8601 string such as "2026-11-29T14:45:26+08:00" or
	// "2026-11-29T06:45:26Z" (no fractional seconds). Document.SetCreated takes a time.Time instead.
	MetadataCreated
	// MetadataModified is the modification date, in the same form as MetadataCreated.
	// Document.SetModified takes a time.Time instead.
	MetadataModified
)

// PageSlot selects one header or footer text for Document.SetPageText. The values match the C ABI
// PDFGEN_SLOT_* ids. Left text starts at x = 50, right text ends at x = 545 and centre text is centred on
// the page; a header baseline is 30 pt from the top edge and a footer baseline 30 pt from the bottom edge.
type PageSlot int32

const (
	// PageSlotHeaderLeft is the left text of the header.
	PageSlotHeaderLeft PageSlot = iota
	// PageSlotHeaderCenter is the centred text of the header.
	PageSlotHeaderCenter
	// PageSlotHeaderRight is the right text of the header.
	PageSlotHeaderRight
	// PageSlotFooterLeft is the left text of the footer.
	PageSlotFooterLeft
	// PageSlotFooterCenter is the centred text of the footer.
	PageSlotFooterCenter
	// PageSlotFooterRight is the right text of the footer.
	PageSlotFooterRight
)

// Band selects the header or the footer for Document.SetPageBandStyle. The values match the C ABI
// PDFGEN_BAND_* ids.
type Band int32

const (
	// BandHeader is the header band at the top of every page.
	BandHeader Band = iota
	// BandFooter is the footer band at the bottom of every page.
	BandFooter
)

// PdfaLevel selects the PDF/A level for Document.SetPdfa. The values match the C ABI PDFGEN_PDFA_* ids.
type PdfaLevel int32

const (
	// PdfaOff writes an ordinary PDF 2.0 file (the default).
	PdfaOff PdfaLevel = 0
	// PdfaA4 writes PDF/A-4 (ISO 19005-4), base level.
	PdfaA4 PdfaLevel = 4
)

// PdfUaLevel selects the PDF/UA level for Document.SetPdfUa. The values match the C ABI PDFGEN_PDFUA_* ids.
type PdfUaLevel int32

const (
	// PdfUaOff writes an ordinary PDF 2.0 file (the default).
	PdfUaOff PdfUaLevel = 0
	// PdfUa2 writes PDF/UA-2 (ISO 14289-2), a tagged file.
	PdfUa2 PdfUaLevel = 2
)

// Permission is one right of an encrypted file that the user password grants: SetEncryption takes them as
// flags to add together with |, or as several arguments. The values match the C ABI PDFGEN_PERM_* ids, each
// a bit of the /P entry of the file. Permission(0) asks for none of them. A value outside 0 to 255 is refused
// by SetEncryption with a *Error with code -3. Permissions are restricted when any of the flags other than
// PermAccessibility is missing.
type Permission int32

const (
	// PermPrint allows printing, at low resolution unless PermPrintHQ is set too.
	PermPrint Permission = 1
	// PermModify allows changing the content.
	PermModify Permission = 2
	// PermCopy allows copying or extracting text and graphics.
	PermCopy Permission = 4
	// PermAnnotate allows adding or changing annotations.
	PermAnnotate Permission = 8
	// PermFillForms allows filling in form fields.
	PermFillForms Permission = 16
	// PermAccessibility is the right to extract text for assistive technology. PDF 2.0 deprecates the bit and
	// requires a writer to set it, so the file always grants it: the flag has no effect, a value with and
	// without it gives the same file, and it does not count towards "restricted".
	PermAccessibility Permission = 32
	// PermAssemble allows inserting, rotating and deleting pages.
	PermAssemble Permission = 64
	// PermPrintHQ allows printing a faithful copy (together with PermPrint).
	PermPrintHQ Permission = 128
	// PermAll is every permission above: the file is not restricted. It is what SetEncryption grants when it
	// is given none.
	PermAll Permission = 255
)

// AnnotKind selects the kind of annotation for Document.AnnotateLast. The values match the C ABI
// PDFGEN_ANNOT_* ids.
type AnnotKind int32

const (
	// AnnotHighlight is a yellow highlight over each line of a text block.
	AnnotHighlight AnnotKind = iota
	// AnnotUnderline is a red line under each line of a text block.
	AnnotUnderline
	// AnnotStrikeOut is a red line through each line of a text block.
	AnnotStrikeOut
	// AnnotNote is a sticky note in the left margin, on a text, image or SVG block.
	AnnotNote
)

// ButtonAction selects what a push button does, for Document.AddPushButton. The values match the C ABI
// PDFGEN_BUTTON_* ids.
type ButtonAction int32

const (
	// ButtonNone does nothing; the target must be nil.
	ButtonNone ButtonAction = iota
	// ButtonSubmit submits the form to the target URL, which is required.
	ButtonSubmit
	// ButtonReset resets the form; the target must be nil.
	ButtonReset
	// ButtonURI opens the target URI, which is required.
	ButtonURI
)

// FieldOptions is what the form field methods of Document share. The zero value is no flags and no tooltip.
// Multiline applies to text fields only and MultiSelect to list boxes only: any other field with either set
// is a *Error with code -3.
type FieldOptions struct {
	// Required: the viewer must have the field filled in.
	Required bool
	// ReadOnly: the viewer does not let the user change the field.
	ReadOnly bool
	// Multiline: a text field takes several lines.
	Multiline bool
	// MultiSelect: a list box lets the user select several choices.
	MultiSelect bool
	// Tooltip is a description for assistive technology, 1 to 256 bytes (checked by Render); empty for none.
	// PDF/UA mode needs one.
	Tooltip string
}

const (
	fieldFlagRequired    = 1
	fieldFlagReadOnly    = 2
	fieldFlagMultiline   = 4
	fieldFlagMultiSelect = 8
)

func (o FieldOptions) flags() C.int32_t {
	var f C.int32_t
	if o.Required {
		f |= fieldFlagRequired
	}
	if o.ReadOnly {
		f |= fieldFlagReadOnly
	}
	if o.Multiline {
		f |= fieldFlagMultiline
	}
	if o.MultiSelect {
		f |= fieldFlagMultiSelect
	}
	return f
}

// Error codes reported by the native library.
const (
	errArg  = -3
	errCore = -4
)

// htmlBookmarks is PDFGEN_HTML_BOOKMARKS, the flag of pdfgen_doc_add_html.
const htmlBookmarks = 1

// Error is a failure reported by the native library. Code is the negative PDFGEN_ERR_* value.
type Error struct {
	Code    int
	Message string
}

func (e *Error) Error() string { return fmt.Sprintf("pdfgen: %s (code %d)", e.Message, e.Code) }

// ErrClosed is returned when a closed Document or Table is used.
var ErrClosed = errors.New("pdfgen: use of closed object")

// lastError returns the calling thread's native error message. The caller must hold the OS thread locked.
func lastError() string { return C.GoString(C.pdfgen_last_error()) }

// call runs f on a locked OS thread and converts a non-zero status into an *Error.
func call(f func() C.int32_t) error {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if rc := f(); rc != 0 {
		return &Error{Code: int(rc), Message: lastError()}
	}
	return nil
}

// Version returns the version of the native library.
func Version() string { return C.GoString(C.pdfgen_version()) }

// cString copies s to C memory; the caller frees it. A NUL inside s would silently end the C string.
func cString(s, name string) (*C.char, error) {
	if strings.IndexByte(s, 0) >= 0 {
		return nil, fmt.Errorf("pdfgen: %s must not contain NUL characters", name)
	}
	return C.CString(s), nil
}

// cStrings copies cells to a C array of C strings; free releases everything.
func cStrings(cells []string) (arr **C.char, free func(), err error) {
	n := max(len(cells), 1)
	arr = (**C.char)(C.malloc(C.size_t(n) * C.size_t(unsafe.Sizeof(uintptr(0)))))
	slots := unsafe.Slice(arr, n)
	made := 0
	free = func() {
		for i := range made {
			C.free(unsafe.Pointer(slots[i]))
		}
		C.free(unsafe.Pointer(arr))
	}
	for i, c := range cells {
		p, err := cString(c, fmt.Sprintf("cells[%d]", i))
		if err != nil {
			free()
			return nil, nil, err
		}
		slots[i] = p
		made++
	}
	return arr, free, nil
}

// owned is a native handle shared by every copy of the Go value that wraps it. The mutex makes Close wait
// for a call in flight and makes concurrent Close calls free the handle once. The handle is untyped
// because cgo's incomplete struct types cannot be type arguments.
type owned struct {
	mu      sync.Mutex
	handle  unsafe.Pointer
	free    func(unsafe.Pointer)
	cleanup runtime.Cleanup
}

// newOwned takes ownership of h. free must not reference the returned value, or it would never be
// collected.
func newOwned(h unsafe.Pointer, free func(unsafe.Pointer)) *owned {
	o := &owned{handle: h, free: free}
	o.cleanup = runtime.AddCleanup(o, free, h)
	return o
}

// use runs f with the live handle, or returns ErrClosed.
func (o *owned) use(f func(unsafe.Pointer) error) error {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.handle == nil {
		return ErrClosed
	}
	return f(o.handle)
}

func (o *owned) close() {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.handle != nil {
		o.cleanup.Stop()
		o.free(o.handle)
		o.handle = nil
	}
}

func freeTable(p unsafe.Pointer) { C.pdfgen_table_free((*C.PdfgenTable)(p)) }
func freeDoc(p unsafe.Pointer)   { C.pdfgen_doc_free((*C.PdfgenDoc)(p)) }

// Table is a table under construction. Close it after adding it to a document.
type Table struct {
	s *owned
}

// NewTable creates a table with the given column widths in points and font size.
func NewTable(columnWidths []float32, fontSize float32) (*Table, error) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	var widths *C.float
	if len(columnWidths) > 0 {
		widths = (*C.float)(unsafe.Pointer(&columnWidths[0]))
	}
	h := C.pdfgen_table_new(widths, C.size_t(len(columnWidths)), C.float(fontSize))
	if h == nil {
		return nil, &Error{Code: errArg, Message: lastError()}
	}
	return &Table{s: newOwned(unsafe.Pointer(h), freeTable)}, nil
}

// Close frees the native table. It is safe to call more than once and from several goroutines.
func (t *Table) Close() {
	if t != nil && t.s != nil {
		t.s.close()
	}
}

func (t *Table) use(f func(*C.PdfgenTable) error) error {
	if t == nil || t.s == nil {
		return ErrClosed
	}
	return t.s.use(func(p unsafe.Pointer) error { return f((*C.PdfgenTable)(p)) })
}

func (t *Table) setCells(cells []string, native func(*C.PdfgenTable, **C.char, C.size_t) C.int32_t) error {
	return t.use(func(h *C.PdfgenTable) error {
		arr, free, err := cStrings(cells)
		if err != nil {
			return err
		}
		defer free()
		return call(func() C.int32_t { return native(h, arr, C.size_t(len(cells))) })
	})
}

// SetHeader sets the header row, repeated on every page the table spans.
func (t *Table) SetHeader(cells ...string) error {
	return t.setCells(cells, func(h *C.PdfgenTable, c **C.char, n C.size_t) C.int32_t {
		return C.pdfgen_table_set_header(h, c, n)
	})
}

// AddRow appends a body row. A row with more cells than columns is only reported by Document.Render.
func (t *Table) AddRow(cells ...string) error {
	return t.setCells(cells, func(h *C.PdfgenTable, c **C.char, n C.size_t) C.int32_t {
		return C.pdfgen_table_add_row(h, c, n)
	})
}

// Document is a document being built. Close it when done.
type Document struct {
	s *owned
}

// NewDocument creates an empty document.
func NewDocument() (*Document, error) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	h := C.pdfgen_doc_new()
	if h == nil {
		return nil, &Error{Code: errCore, Message: "pdfgen_doc_new returned null"}
	}
	return &Document{s: newOwned(unsafe.Pointer(h), freeDoc)}, nil
}

// Close frees the native document. It is safe to call more than once and from several goroutines.
func (d *Document) Close() {
	if d != nil && d.s != nil {
		d.s.close()
	}
}

func (d *Document) use(f func(*C.PdfgenDoc) error) error {
	if d == nil || d.s == nil {
		return ErrClosed
	}
	return d.s.use(func(p unsafe.Pointer) error { return f((*C.PdfgenDoc)(p)) })
}

// AddText adds a wrapped paragraph. Text must be valid UTF-8 without NUL characters.
func (d *Document) AddText(text string, font Font, size float32) error {
	return d.addText(text, int32(font), size)
}

func (d *Document) addText(text string, font int32, size float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(text, "text")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_add_text(h, c, C.int32_t(font), C.float(size)) })
	})
}

// CustomFont is a TrueType font added to one Document with Document.AddFont. It is valid for that
// document only (and for copies of the Document value, which share its native handle); using it with
// another Document is an error. Pass it to Document.AddTextWithFont.
type CustomFont struct {
	s    *owned
	code int32
}

// AddFont adds a TrueType font (a single font with glyf outlines; not CFF/OpenType, a collection or a
// variable font) and returns a handle for Document.AddTextWithFont. The bytes are copied. Only the glyphs
// the document uses are embedded. There is no text shaping (no kerning, ligatures, bidirectional text or
// complex scripts). The caller is responsible for the font's licence; a font whose OS/2 fsType forbids
// embedding, subsetting or outlines is rejected, as is anything that is not a usable font (a *Error with
// code -4 and the reason in Message).
func (d *Document) AddFont(ttf []byte) (*CustomFont, error) {
	var code C.int32_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_font(h, bytesPtr(ttf), C.size_t(len(ttf)), &code)
		})
	})
	if err != nil {
		return nil, err
	}
	return &CustomFont{s: d.s, code: int32(code)}, nil
}

// AddTextWithFont is AddText with a font from Document.AddFont. A font from another Document is
// rejected before any native call.
func (d *Document) AddTextWithFont(text string, font *CustomFont, size float32) error {
	if font == nil {
		return errors.New("pdfgen: font must not be nil")
	}
	if d == nil || font.s != d.s {
		return errors.New("pdfgen: font belongs to a different document")
	}
	return d.addText(text, font.code, size)
}

// NameFont gives a font from Document.AddFont a name that the CSS font-family of Document.AddHtml can use:
// 1 to 64 characters without control characters, commas, quotes or backslashes. Names compare without
// regard to ASCII case or to runs of white space; a regular and a bold face of one family are two names,
// "Name" and "Name Bold". A bad name, a name already taken, or more than 256 names is a *Error with code -3
// and changes nothing. A font from another Document is rejected before any native call.
func (d *Document) NameFont(name string, font *CustomFont) error {
	if font == nil {
		return errors.New("pdfgen: font must not be nil")
	}
	if d == nil || font.s != d.s {
		return errors.New("pdfgen: font belongs to a different document")
	}
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(name, "font name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_name_font(h, c, C.int32_t(font.code)) })
	})
}

// SetLimit sets one limit of the document to value, which must lie between the limit's lowest value and its
// default (see the Limit constants). The default is also the highest value, so no value above it is accepted.
// Call it before AddFont and AddPNG: the font limits and the content-bytes limit apply when a font is added, and
// the content-bytes limit when a PNG is added; pages, columns and content bytes apply when the document is
// rendered, where exceeding one makes Render fail. An
// unknown limit, a value out of range, or fonts already added that do not fit the new value (more fonts than
// LimitFonts, a font file larger than LimitFontFileBytes, or font files together above LimitContentBytes)
// is a *Error with code -3, and the old limit stays. The one exception is a value above math.MaxUint, which
// exists only where uint is 32 bits: it is rejected before any native call with a plain error (not a
// *Error), like the other argument checks made in Go, and the old limit stays.
func (d *Document) SetLimit(limit Limit, value uint64) error {
	if value > uint64(math.MaxUint) {
		return fmt.Errorf("pdfgen: limit value %d does not fit in size_t", value)
	}
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_set_limit(h, C.int32_t(limit), C.size_t(value)) })
	})
}

// GetLimit returns the current value of one limit of the document. An unknown limit is a *Error with
// code -3.
func (d *Document) GetLimit(limit Limit) (uint64, error) {
	var value C.size_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_limit(h, C.int32_t(limit), &value) })
	})
	if err != nil {
		return 0, err
	}
	return uint64(value), nil
}

// SetMetadata sets one metadata field of the document, or clears it when value is the empty string. Text
// fields (title, author, subject, keywords, creator, producer) take 1 to 65536 bytes (64 KiB) of UTF-8
// without control characters other than TAB, LF and CR; MetadataLanguage takes a BCP 47 tag; the two date
// fields take an ISO 8601 string, "YYYY-MM-DDTHH:MM:SS" followed by "Z" or "+HH:MM" / "-HH:MM", with no
// fractional seconds (Document.SetCreated and Document.SetModified take a time.Time instead). Nothing is
// written by default and nothing comes from the clock or the environment.
//
// GetMetadata reads a field back. Set metadata before Render; it is written then. The
// empty string clears the field; when no field is left set, Render writes no metadata objects. An unknown
// field or a rejected value (a control character, a value over 64 KiB, a bad language tag, a bad date) is a
// *Error with code -3, and the old value stays. A value that contains a NUL character is rejected before
// any native call with a plain error (not a *Error), like the other argument checks made in Go, and the old
// value stays.
func (d *Document) SetMetadata(field MetadataField, value string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(value, "metadata value")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_set_metadata(h, C.int32_t(field), c) })
	})
}

// SetPdfa sets the PDF/A level Render conforms to: PdfaOff (the default) or PdfaA4. A PDF/A file has an XMP
// stream with the PDF/A identification (even with no metadata), no Info dictionary (the dates are in the
// XMP), an sRGB output intent and the Print flag on link annotations, and it embeds every font. The four
// built-in faces are not embedded, so every piece of text needs a font from AddFont (AddTextWithFont) and a
// table needs AddTableWithFont. Render fails with a *Error with code -4, and a message that names the block
// (its zero-based position among the blocks added, and its kind) or the band, for text or a table in a
// built-in face, a header or footer with text in a built-in face, an SVG with text, or a character the added
// font has no glyph for (this includes the digits of {page}). Set the language with SetMetadata too: PDF/A-4
// recommends it. A level other than PdfaOff or PdfaA4 is a *Error with code -3, and the old level stays.
func (d *Document) SetPdfa(level PdfaLevel) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_set_pdfa(h, C.int32_t(level)) })
	})
}

// SetPdfUa sets the PDF/UA level Render conforms to: PdfUaOff (the default) or PdfUa2. A PDF/UA-2 file is
// tagged: it has a structure tree, marked content, the document title and language, and the PDF/UA
// identification in the XMP. Render fails with a *Error with code -4, and a message that names the block (its
// zero-based position among the blocks added, and its kind), for text, a table, or a header or footer in a
// built-in face (use a font from AddFont), a missing title or language (SetMetadata with MetadataTitle and
// MetadataLanguage), an image or SVG with neither alternative text (AltLast) nor ArtifactLast, a heading
// level that skips (the first heading is level 1), or a link on an image with no alternative text. The roles
// of HeadingLast, AltLast and ArtifactLast are accepted whether or not PDF/UA is on, and ignored when it is
// off. It combines with SetPdfa. A level other than PdfUaOff or PdfUa2 is a *Error with code -3, and the old
// level stays.
func (d *Document) SetPdfUa(level PdfUaLevel) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_set_pdfua(h, C.int32_t(level)) })
	})
}

// SetEncryption encrypts the file Render writes with AES-256 (AES in CBC mode, the standard security handler
// of ISO 32000-2, revision 6). userPassword opens the file with the rights of permissions; the empty string is
// the empty password, which anyone can use (the restrictions still apply). ownerPassword opens it with every
// right; the empty string means the same as userPassword. The native library takes an absent password and an
// empty one to be the same, so strings reach every input it can tell apart.
//
// permissions are added together (PermPrint, PermCopy allows printing and copying and nothing else); with none
// given the file allows everything (PermAll), and Permission(0) asks for nothing. They are a request: a
// reader that honours them binds whoever opened the file with the user password, and one that does not
// ignores them. The password is the protection, not the permissions. PermAccessibility has no effect: PDF 2.0
// requires the file to grant it, so it is always granted.
//
// A password is UTF-8 of at most 127 bytes without control characters, and is used as it is: full SASLprep
// (RFC 4013) is not implemented, so use printable ASCII for a password that must open in every reader. Each
// Render draws a new key, so two renders of one document differ. A document that never calls SetEncryption
// renders exactly as before.
//
// SetEncryption refuses, with a *Error with code -4 and the reason in Message: both passwords empty; an empty
// userPassword with permissions that are not restricted (anyone could open the file and do everything);
// restricted permissions with an ownerPassword that is empty or equal to userPassword (a reader cannot tell
// the two apart, so the restrictions would bind nobody; use two different passwords); and
// a password with a control character (C0, DEL or C1). An empty userPassword with a different, non-empty
// ownerPassword and restricted permissions is accepted: it is a file anyone can open but only the owner can
// change. A password over 127 bytes or permissions outside 0 to 255 is a *Error with code -3, and a password
// that is not valid UTF-8 is a *Error with code -2. A password that contains a NUL character is rejected
// before any native call with a plain error (not a *Error), like the other argument checks made in Go: a C
// string ends at the NUL, so it would silently become a shorter, weaker password. After any of these the
// earlier encryption settings stay. Render fails with a *Error with code -4 for a PDF/A document (see SetPdfa;
// PDF/A forbids encryption); PDF/UA (see SetPdfUa) combines with encryption. ClearEncryption switches it off
// again.
func (d *Document) SetEncryption(userPassword, ownerPassword string, permissions ...Permission) error {
	perms := PermAll
	if len(permissions) > 0 {
		perms = 0
		for _, p := range permissions {
			perms |= p
		}
	}
	return d.use(func(h *C.PdfgenDoc) error {
		user, err := optCString(userPassword, "user password")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(user))
		owner, err := optCString(ownerPassword, "owner password")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(owner))
		return call(func() C.int32_t {
			return C.pdfgen_doc_set_encryption(h, C.PDFGEN_ENCRYPT_AES256, user, owner, C.int32_t(perms))
		})
	})
}

// ClearEncryption switches encryption off: Render writes a file that is not encrypted again, whatever
// SetEncryption set. It is also what a document that never called SetEncryption does.
func (d *Document) ClearEncryption() error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_set_encryption(h, C.PDFGEN_ENCRYPT_OFF, nil, nil, 0) })
	})
}

// SetCreated sets the creation date of the document from t, or clears it when t is the zero time.Time
// (t.IsZero(); the one instant 0001-01-01T00:00:00Z therefore cannot be set, use SetMetadata with
// MetadataCreated for that). It is written with t's own offset ("+HH:MM" or "-HH:MM"), or as "Z" when the
// offset is zero; use t.UTC() to write UTC. Fractional seconds are truncated, not rounded. An offset with a
// seconds part (e.g. +05:30:15) is cut toward zero to whole minutes (+05:30) and the local time is
// recomputed, so the instant is preserved (as in the Java binding). Years outside 1 to 9999 are not
// special-cased: the native library rejects them with a *Error with code -3, and the old date stays.
// ClearCreated clears it too. GetCreated reads it back; set it before Render. See SetMetadata for the other rules.
func (d *Document) SetCreated(t time.Time) error {
	return d.SetMetadata(MetadataCreated, formatDate(t))
}

// SetModified is SetCreated for the modification date: it sets it from t, or clears it when t is the zero
// time.Time.
func (d *Document) SetModified(t time.Time) error {
	return d.SetMetadata(MetadataModified, formatDate(t))
}

// SetPageText sets the text of one header or footer slot, or clears the slot when text is the empty string.
// A text is at most 1024 bytes of UTF-8 without control characters other than TAB (drawn as a space). It
// may hold {page} (the page number), {pages} (the number of the last page: the first page number plus the
// page count minus 1), {{ and }} (a literal { and }); any other { or } is rejected. Nothing is set by
// default, and a document whose slots are all empty renders as without this call.
//
// GetPageText reads it back. Set the text before Render. An unknown slot or a rejected text is a *Error with code
// -3, invalid UTF-8 is a *Error with code -2, and the old text stays. A text that contains a NUL character
// is rejected before any native call with a plain error (not a *Error), like the other argument checks
// made in Go, and the old text stays. Render fails with a *Error with code -4 if the slots of a band
// overlap on some page or one is wider than the text width (495 pt by default).
func (d *Document) SetPageText(slot PageSlot, text string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(text, "page text")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_set_page_text(h, C.int32_t(slot), c) })
	})
}

// SetPageBandStyle sets the font and size in points (1 to 20) of the header or the footer. The default is
// Helvetica at 9 pt. An unknown band or a size outside 1 to 20 (or NaN) is a *Error with code -3, and the
// old style stays. Use SetPageBandStyleWithFont for a font from Document.AddFont.
func (d *Document) SetPageBandStyle(band Band, font Font, size float32) error {
	return d.setPageBandStyle(band, int32(font), size)
}

// SetPageBandStyleWithFont is SetPageBandStyle with a font from Document.AddFont. A font from another
// Document is rejected before any native call.
func (d *Document) SetPageBandStyleWithFont(band Band, font *CustomFont, size float32) error {
	if font == nil {
		return errors.New("pdfgen: font must not be nil")
	}
	if d == nil || font.s != d.s {
		return errors.New("pdfgen: font belongs to a different document")
	}
	return d.setPageBandStyle(band, font.code, size)
}

func (d *Document) setPageBandStyle(band Band, font int32, size float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_set_page_band_style(h, C.int32_t(band), C.int32_t(font), C.float(size))
		})
	})
}

// SetPageNumbering sets the number {page} shows on the first page (default 1, at most 1000000) and, if
// skipFirstPage is true, leaves the first page without header and footer (its number still counts). A
// firstPageNumber above 1000000 is a *Error with code -3, and the old values stay.
func (d *Document) SetPageNumbering(firstPageNumber uint32, skipFirstPage bool) error {
	skip := C.int32_t(0)
	if skipFirstPage {
		skip = 1
	}
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_set_page_numbering(h, C.uint32_t(firstPageNumber), skip)
		})
	})
}

// SetPage sets the page size and the margins, all in points (1/72 inch). The default is A4, 595 x 842, with
// 50 pt margins on every side. The width and the height must lie between 72 and 14400, each margin must be
// finite and at least 0, and the text area (the page less its margins) must stay at least 36 pt wide and
// 36 pt tall. A value outside these rules, or NaN, is a *Error with code -3 and the message "bad dimension:
// ...", and the old page stays. Call it before AddHtml: HTML tables are sized to the text width when the
// HTML is added. Every page of the document gets the size as its /MediaBox. A document that never calls
// SetPage renders exactly as before.
func (d *Document) SetPage(width, height, marginTop, marginRight, marginBottom, marginLeft float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_set_page(h, C.float(width), C.float(height),
				C.float(marginTop), C.float(marginRight), C.float(marginBottom), C.float(marginLeft))
		})
	})
}

// formatDate returns t as "YYYY-MM-DDTHH:MM:SS" plus "Z" or "+HH:MM" / "-HH:MM" (no fraction), or "" for the
// zero time, which clears the field. A sub-minute part of the zone offset is cut toward zero and the local
// time recomputed so the instant is unchanged.
func formatDate(t time.Time) string {
	if t.IsZero() {
		return ""
	}
	if _, off := t.Zone(); off%60 != 0 {
		t = t.In(time.FixedZone("", off-off%60))
	}
	return t.Format("2006-01-02T15:04:05Z07:00")
}

// ClearCreated clears the creation date, so that Render writes none. It is SetMetadata(MetadataCreated, "").
func (d *Document) ClearCreated() error {
	return d.SetMetadata(MetadataCreated, "")
}

// ClearModified clears the modification date, so that Render writes none. It is
// SetMetadata(MetadataModified, "").
func (d *Document) ClearModified() error {
	return d.SetMetadata(MetadataModified, "")
}

// PageSetup is the page size and the margins of a document, in points, as SetPage takes them.
type PageSetup struct {
	Width, Height                                    float32
	MarginTop, MarginRight, MarginBottom, MarginLeft float32
}

// GetPage returns the page size and the margins in points: 595 x 842 with 50 on every side until SetPage
// changes them.
func (d *Document) GetPage() (PageSetup, error) {
	var w, h, mt, mr, mb, ml C.float
	err := d.use(func(doc *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_page(doc, &w, &h, &mt, &mr, &mb, &ml) })
	})
	if err != nil {
		return PageSetup{}, err
	}
	return PageSetup{
		Width: float32(w), Height: float32(h),
		MarginTop: float32(mt), MarginRight: float32(mr), MarginBottom: float32(mb), MarginLeft: float32(ml),
	}, nil
}

// readText runs a native reader that returns a text buffer. The buffer is copied and released once with the
// length the call returned. ok is false when the text is not set (a NULL buffer), which is not an error.
func (d *Document) readText(native func(*C.PdfgenDoc, **C.uint8_t, *C.size_t) C.int32_t) (text string, ok bool, err error) {
	err = d.use(func(h *C.PdfgenDoc) error {
		var data *C.uint8_t
		var n C.size_t
		if err := call(func() C.int32_t { return native(h, &data, &n) }); err != nil {
			return err
		}
		defer C.pdfgen_buffer_free(data, n)
		if data == nil {
			return nil
		}
		// n counts the NUL that ends the text.
		text = string(unsafe.Slice((*byte)(unsafe.Pointer(data)), int(n)-1))
		ok = true
		return nil
	})
	if err != nil {
		return "", false, err
	}
	return text, ok, nil
}

// GetMetadata returns one metadata field as stored (UTF-8, including characters outside the BMP). ok is false
// when the field is not set (never set, or cleared), which is not an error. A date comes back as
// "YYYY-MM-DDTHH:MM:SS" followed by "Z" or "+HH:MM" / "-HH:MM" (an offset of +00:00 comes back as "Z"). An
// unknown field is a *Error with code -3.
func (d *Document) GetMetadata(field MetadataField) (value string, ok bool, err error) {
	return d.readText(func(h *C.PdfgenDoc, data **C.uint8_t, n *C.size_t) C.int32_t {
		return C.pdfgen_doc_get_metadata(h, C.int32_t(field), data, n)
	})
}

func (d *Document) getDate(field MetadataField) (time.Time, bool, error) {
	s, ok, err := d.GetMetadata(field)
	if err != nil || !ok {
		return time.Time{}, false, err
	}
	t, err := time.Parse("2006-01-02T15:04:05Z07:00", s)
	if err != nil {
		return time.Time{}, false, fmt.Errorf("pdfgen: unreadable date %q: %w", s, err)
	}
	return t, true, nil
}

// GetCreated returns the creation date with the offset it was set with (a zero offset is UTC). ok is false
// when the date is not set.
func (d *Document) GetCreated() (t time.Time, ok bool, err error) {
	return d.getDate(MetadataCreated)
}

// GetModified is GetCreated for the modification date.
func (d *Document) GetModified() (t time.Time, ok bool, err error) {
	return d.getDate(MetadataModified)
}

// GetPageText returns the text of one header or footer slot as set, with {page}, {pages}, {{ and }} as
// written, not expanded. ok is false when the slot has no text. An unknown slot is a *Error with code -3.
func (d *Document) GetPageText(slot PageSlot) (text string, ok bool, err error) {
	return d.readText(func(h *C.PdfgenDoc, data **C.uint8_t, n *C.size_t) C.int32_t {
		return C.pdfgen_doc_get_page_text(h, C.int32_t(slot), data, n)
	})
}

// BandStyle is the font and size of a header or footer band. When CustomFont is nil the font is the built-in
// Font; otherwise it is the font from Document.AddFont and Font is not meaningful. Size is in points.
type BandStyle struct {
	Font       Font
	CustomFont *CustomFont
	Size       float32
}

// GetPageBandStyle returns the font and size of the header or the footer band (Helvetica, 9 until
// SetPageBandStyle changes it). A font added with AddFont comes back as a *CustomFont of this document, which
// SetPageBandStyleWithFont and the other WithFont methods accept; it is a new value for the same font, so
// compare fonts by FontNameWithFont, not by pointer. An unknown band is a *Error with code -3.
func (d *Document) GetPageBandStyle(band Band) (BandStyle, error) {
	var font C.int32_t
	var size C.float
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_page_band_style(h, C.int32_t(band), &font, &size) })
	})
	if err != nil {
		return BandStyle{}, err
	}
	if int32(font) > int32(TimesBoldItalic) {
		return BandStyle{CustomFont: &CustomFont{s: d.s, code: int32(font)}, Size: float32(size)}, nil
	}
	return BandStyle{Font: Font(font), Size: float32(size)}, nil
}

// PageNumbering is what SetPageNumbering sets.
type PageNumbering struct {
	FirstPageNumber uint32
	SkipFirstPage   bool
}

// GetPageNumbering returns the number {page} shows on the first page (1 until changed) and whether the first
// page has no header and footer.
func (d *Document) GetPageNumbering() (PageNumbering, error) {
	var first C.uint32_t
	var skip C.int32_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_page_numbering(h, &first, &skip) })
	})
	if err != nil {
		return PageNumbering{}, err
	}
	return PageNumbering{FirstPageNumber: uint32(first), SkipFirstPage: skip != 0}, nil
}

// GetPdfa returns the PDF/A level: PdfaOff or PdfaA4.
func (d *Document) GetPdfa() (PdfaLevel, error) {
	var level C.int32_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_pdfa(h, &level) })
	})
	if err != nil {
		return 0, err
	}
	return PdfaLevel(level), nil
}

// GetPdfUa returns the PDF/UA level: PdfUaOff or PdfUa2.
func (d *Document) GetPdfUa() (PdfUaLevel, error) {
	var level C.int32_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_pdfua(h, &level) })
	})
	if err != nil {
		return 0, err
	}
	return PdfUaLevel(level), nil
}

// EncryptionInfo is the encryption of a document as SetEncryption set it. The passwords are secrets and can
// not be read back.
type EncryptionInfo struct {
	// Enabled is true after SetEncryption and false after ClearEncryption or when it was never called.
	Enabled bool
	// Permissions is the sum of the Perm flags as passed to SetEncryption (PermAccessibility only if it was
	// passed), or 0 when Enabled is false. SetEncryption accepts it back as one argument.
	Permissions Permission
}

// GetEncryption returns whether encryption is on and the permissions asked for. A SetEncryption that was
// refused leaves the previous values.
func (d *Document) GetEncryption() (EncryptionInfo, error) {
	var level, perms C.int32_t
	err := d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_get_encryption(h, &level, &perms) })
	})
	if err != nil {
		return EncryptionInfo{}, err
	}
	return EncryptionInfo{Enabled: level == C.PDFGEN_ENCRYPT_AES256, Permissions: Permission(perms)}, nil
}

// ownFont returns the native code of font, or an error for a nil font or one from another Document.
func (d *Document) ownFont(font *CustomFont) (int32, error) {
	if font == nil {
		return 0, errors.New("pdfgen: font must not be nil")
	}
	if d == nil || font.s != d.s {
		return 0, errors.New("pdfgen: font belongs to a different document")
	}
	return font.code, nil
}

func (d *Document) fontName(font int32) (string, error) {
	name, _, err := d.readText(func(h *C.PdfgenDoc, data **C.uint8_t, n *C.size_t) C.int32_t {
		return C.pdfgen_doc_font_name(h, C.int32_t(font), data, n)
	})
	return name, err
}

// FontName returns the PostScript name of a built-in face (Helvetica, Helvetica-Bold, Courier, Times-Roman
// and so on). A value that is not one of the twelve is a *Error with code -3.
func (d *Document) FontName(font Font) (string, error) {
	return d.fontName(int32(font))
}

// FontNameWithFont is FontName for a font from Document.AddFont: the name its file declares, cut to the
// characters A-Z a-z 0-9 _ - and 40 of them, or "Embedded" if there is none. A font from another Document is
// rejected before any native call.
func (d *Document) FontNameWithFont(font *CustomFont) (string, error) {
	code, err := d.ownFont(font)
	if err != nil {
		return "", err
	}
	return d.fontName(code)
}

// TextWidth returns the width in points of text on one line in a built-in face at size points: the sum of the
// advance widths times size / 1000, without kerning or wrapping. A newline is one more character. The faces
// are WinAnsi: printable ASCII and U+00A0 to U+00FF are themselves, and every other character (controls,
// the euro sign, curly quotes, Cyrillic, CJK, emoji) is measured as the "?" that AddText draws in its place.
// The empty string is 0. A size that is not finite and above 0, or so large that the width is not finite, or
// a font that is not one of the twelve, is a *Error with code -3; invalid UTF-8 is a *Error with code -2; a
// text with a NUL character is rejected before any native call with a plain error (not a *Error).
func (d *Document) TextWidth(text string, font Font, size float32) (float32, error) {
	return d.textWidth(text, int32(font), size)
}

// TextWidthWithFont is TextWidth for a font from Document.AddFont, measured by its glyph advances: a
// character the font has no glyph for counts as the advance of glyph 0, and none counts for less than 1/1000
// em. A font from another Document is rejected before any native call.
func (d *Document) TextWidthWithFont(text string, font *CustomFont, size float32) (float32, error) {
	code, err := d.ownFont(font)
	if err != nil {
		return 0, err
	}
	return d.textWidth(text, code, size)
}

func (d *Document) textWidth(text string, font int32, size float32) (float32, error) {
	var width C.float
	err := d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(text, "text")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t {
			return C.pdfgen_doc_text_width(h, c, C.int32_t(font), C.float(size), &width)
		})
	})
	if err != nil {
		return 0, err
	}
	return float32(width), nil
}

// AddPageBreak starts a new page.
func (d *Document) AddPageBreak() error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_add_page_break(h) })
	})
}

// bytesPtr returns a pointer to the first byte of b, or nil for an empty slice.
func bytesPtr(b []byte) *C.uint8_t {
	if len(b) == 0 {
		return nil
	}
	return (*C.uint8_t)(unsafe.Pointer(&b[0]))
}

// AddRawImage adds 8-bit RGB (channels 3) or gray (channels 1) pixels, drawn widthPt points wide.
func (d *Document) AddRawImage(width, height, channels uint32, pixels []byte, widthPt float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_image_raw(h, C.uint32_t(width), C.uint32_t(height), C.uint32_t(channels),
				bytesPtr(pixels), C.size_t(len(pixels)), C.float(widthPt))
		})
	})
}

// AddJPEG embeds a JPEG file unchanged, drawn widthPt points wide.
func (d *Document) AddJPEG(jpeg []byte, widthPt float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_image_jpeg(h, bytesPtr(jpeg), C.size_t(len(jpeg)), C.float(widthPt))
		})
	})
}

// AddPNG adds a PNG, widthPt points wide; the height follows its aspect ratio. Any colour type and bit depth is
// accepted. An alpha channel or a tRNS chunk becomes a soft mask. data is copied. A file that is not a PNG the
// engine can read, or that would decode to more than LimitContentBytes leaves after the image data the document
// already holds (refused before it is inflated), is a *Error with code -4 and the document is unchanged. A
// widthPt that is not finite and above 0 is a *Error with code -3.
func (d *Document) AddPNG(data []byte, widthPt float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_image_png(h, bytesPtr(data), C.size_t(len(data)), C.float(widthPt))
		})
	})
}

// AddSvg adds an SVG as vector graphics, widthPt points wide; the height follows its aspect ratio. data is
// UTF-8 SVG text and is copied. It is parsed now: a document outside the supported subset (see the README),
// malformed XML or one over the limits is a *Error with code -4 whose message has the line and the feature,
// and the document is unchanged. So is an SVG that would take all the SVGs of the document past a document-wide
// total (see the README), with the total in the message and no line. A widthPt that is not finite and above 0 is
// a *Error with code -3.
func (d *Document) AddSvg(data []byte, widthPt float32) error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_svg(h, bytesPtr(data), C.size_t(len(data)), C.float(widthPt))
		})
	})
}

// AddSvgString is AddSvg for SVG text in a string. A string that is not valid UTF-8 is rejected by the core
// like any other bad SVG.
func (d *Document) AddSvgString(svg string, widthPt float32) error {
	return d.AddSvg([]byte(svg), widthPt)
}

// AddHtml parses a page or fragment of HTML and appends its blocks, in order: headings, paragraphs, lists,
// tables, links and the rest of the documented subset of HTML and CSS (see the README). html is UTF-8 and at
// most 16 MiB; it is copied. With bookmarks each heading h1 to h6 also gets a bookmark. The page may name
// fonts added with NameFont in font-family. Anything outside the subset, and any HTML over 16 MiB, is a
// *Error with code -4 whose message names it and its line, and the document is unchanged; invalid UTF-8 is
// a *Error with code -2.
func (d *Document) AddHtml(html string, bookmarks bool) error {
	flags := C.int32_t(0)
	if bookmarks {
		flags = htmlBookmarks
	}
	return d.use(func(h *C.PdfgenDoc) error {
		var p *C.uint8_t
		if len(html) > 0 {
			p = (*C.uint8_t)(unsafe.Pointer(unsafe.StringData(html)))
		}
		err := call(func() C.int32_t { return C.pdfgen_doc_add_html(h, p, C.size_t(len(html)), flags) })
		runtime.KeepAlive(html)
		return err
	})
}

// AddTable copies the table into the document; the caller still owns t.
func (d *Document) AddTable(t *Table) error {
	// Lock order is always document, then table; nothing locks them the other way round.
	return d.use(func(dh *C.PdfgenDoc) error {
		return t.use(func(th *C.PdfgenTable) error {
			return call(func() C.int32_t { return C.pdfgen_doc_add_table(dh, th) })
		})
	})
}

// AddTableWithFont is AddTable with the header and the body set in a font from Document.AddFont. Widths
// come from the font's advances. An added font is one face, so the header is not bold: its grey shading
// marks it. A font from another Document is rejected before any native call.
func (d *Document) AddTableWithFont(t *Table, font *CustomFont) error {
	if font == nil {
		return errors.New("pdfgen: font must not be nil")
	}
	if d == nil || font.s != d.s {
		return errors.New("pdfgen: font belongs to a different document")
	}
	// Lock order is always document, then table; nothing locks them the other way round.
	return d.use(func(dh *C.PdfgenDoc) error {
		return t.use(func(th *C.PdfgenTable) error {
			return call(func() C.int32_t { return C.pdfgen_doc_add_table_with_font(dh, th, C.int32_t(font.code)) })
		})
	})
}

// AddAnchor adds a named destination at the place of the next content, for LinkLastToAnchor. The name
// rules (a name is checked when the document is rendered) are those of the core: Render fails with a
// *Error with code -4 for a bad or duplicate name. Invalid UTF-8 is a *Error with code -2. A name that
// contains a NUL character is rejected before any native call with a plain error (not a *Error).
func (d *Document) AddAnchor(name string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(name, "anchor name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_add_anchor(h, c) })
	})
}

// AddBookmark adds an entry of the outline a viewer shows, for the place of the next content. level is 1
// to 8: the first bookmark is level 1 and each next one is at most one deeper than the one before. A level
// outside 1 to 8 is a *Error with code -3 and nothing is added. The title (1 to 1024 bytes of UTF-8
// without control characters other than TAB, LF and CR) and the level order are checked by Render, which
// fails with a *Error with code -4. A title that contains a NUL character is rejected before any native
// call with a plain error (not a *Error).
func (d *Document) AddBookmark(title string, level int) error {
	if level < math.MinInt32 || level > math.MaxInt32 {
		return &Error{Code: errArg, Message: "bookmark level must be 1 to 8"}
	}
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(title, "bookmark title")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_add_bookmark(h, c, C.int32_t(level)) })
	})
}

// LinkLastToURI makes the most recently added text, image or SVG block a link to uri: all of it is clickable.
// uri is 1 to 2048 bytes of printable ASCII (percent-encode a space or a non-ASCII character) with an
// allowed scheme. A rejected uri, no block, a last block that is not text, an image or an SVG, or one that is
// already a link is a *Error with code -3 whose message says why; the document is unchanged.
func (d *Document) LinkLastToURI(uri string) error {
	return d.linkLast(0, uri, "uri")
}

// LinkLastToAnchor makes the most recently added text, image or SVG block a link to the anchor name, added
// with AddAnchor before or after the block; Render fails with a *Error with code -4 if there is none. The
// errors of LinkLastToURI apply.
func (d *Document) LinkLastToAnchor(name string) error {
	return d.linkLast(1, name, "anchor name")
}

func (d *Document) linkLast(kind int32, target, what string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(target, what)
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_link_last(h, C.int32_t(kind), c) })
	})
}

// HeadingLast makes the most recently added text block a heading of level 1 to 6 (a text block is a paragraph
// by default). A level outside 1 to 6, no block, a last block that is not text, or one that already has a
// role is a *Error with code -3 whose message says why; the document is unchanged.
func (d *Document) HeadingLast(level int) error {
	if level < math.MinInt32 || level > math.MaxInt32 {
		return &Error{Code: errArg, Message: "heading level must be 1 to 6"}
	}
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_heading_last(h, C.int32_t(level)) })
	})
}

// AltLast gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8 without
// control characters other than TAB, LF and CR. A rejected text, no block, a last block that is not an image
// or an SVG, or one that already has a role is a *Error with code -3 whose message says why; the document is
// unchanged. Invalid UTF-8 is a *Error with code -2. A text that contains a NUL character is rejected before
// any native call with a plain error (not a *Error).
func (d *Document) AltLast(text string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(text, "alternative text")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_alt_last(h, c) })
	})
}

// ArtifactLast marks the most recently added image, SVG or text block as decorative: an artifact, skipped by
// assistive technology. No block, a last block that is not an image, an SVG or text, or one that already has
// a role is a *Error with code -3 whose message says why; the document is unchanged.
func (d *Document) ArtifactLast() error {
	return d.use(func(h *C.PdfgenDoc) error {
		return call(func() C.int32_t { return C.pdfgen_doc_artifact_last(h) })
	})
}

// AnnotateLast annotates the most recently added block; contents is the annotation's text, 1 to 4096 bytes.
// AnnotHighlight, AnnotUnderline and AnnotStrikeOut mark every line of a text block; AnnotNote goes on a
// text, image or SVG block. A block carries at most one annotation of each kind and may also be a link. An
// unknown kind, a rejected text, no block, a last block the kind does not apply to or a repeated kind is a
// *Error with code -3 whose message says why; the document is unchanged. A contents that contains a NUL
// character is rejected before any native call with a plain error (not a *Error).
func (d *Document) AnnotateLast(kind AnnotKind, contents string) error {
	return d.use(func(h *C.PdfgenDoc) error {
		c, err := cString(contents, "annotation contents")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		return call(func() C.int32_t { return C.pdfgen_doc_annotate_last(h, C.int32_t(kind), c) })
	})
}

// optCString is cString, but an empty s is a NULL pointer (no string).
func optCString(s, name string) (*C.char, error) {
	if s == "" {
		return nil, nil
	}
	return cString(s, name)
}

// AddTextField adds a text field holding value as a block at the left margin, width by height points (8 to
// 495 by 8 to 700). The field rules (the name: 1 to 128 printable ASCII bytes without '.', unique in the
// document; sizes; value; tooltip) are checked by Render, which fails with a *Error with code -4 naming the
// block. A size that is not finite and above 0, or a flag the field does not take, is a *Error with code -3
// at once and nothing is added. A string that contains a NUL character is rejected before any native call
// with a plain error (not a *Error). PDF/UA mode needs a tooltip and refuses text fields; PDF/A mode refuses
// every field.
func (d *Document) AddTextField(name, value string, width, height float32, opts FieldOptions) error {
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		v, err := cString(value, "field value")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(v))
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_text_field(h, n, v, C.float(width), C.float(height), opts.flags(), t)
		})
	})
}

// AddCheckbox adds a check box as a block, a square of size points (8 to 100), ticked if checked. Errors as
// for AddTextField.
func (d *Document) AddCheckbox(name string, checked bool, size float32, opts FieldOptions) error {
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		var on C.int32_t
		if checked {
			on = 1
		}
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_checkbox(h, n, on, C.float(size), opts.flags(), t)
		})
	})
}

// AddRadio adds one radio button of the group (the field's name) as a block, a square of size points (8 to
// 100), on if selected. exportValue is the group's value when this button is on (1 to 64 printable ASCII
// bytes without '/', unique in the group). Add the buttons of a group one after the other; at most one is
// selected. Errors as for AddTextField.
func (d *Document) AddRadio(group, exportValue string, selected bool, size float32, opts FieldOptions) error {
	return d.use(func(h *C.PdfgenDoc) error {
		g, err := cString(group, "radio group")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(g))
		e, err := cString(exportValue, "export value")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(e))
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		var on C.int32_t
		if selected {
			on = 1
		}
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_radio(h, g, e, on, C.float(size), opts.flags(), t)
		})
	})
}

// AddDropdown adds a drop-down of choices (1 to 256 strings of 1 to 256 bytes) as a block. selected is the
// index of the chosen choice, or -1 for none; any other negative value is a *Error with code -3, and an
// index past the choices is reported by Render (code -4). Errors as for AddTextField.
func (d *Document) AddDropdown(name string, choices []string, selected int, width, height float32, opts FieldOptions) error {
	if selected < -1 || selected > math.MaxInt32 {
		return &Error{Code: errArg, Message: "selected must be -1 or an option index"}
	}
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		arr, free, err := cStrings(choices)
		if err != nil {
			return err
		}
		defer free()
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_dropdown(h, n, arr, C.size_t(len(choices)), C.int32_t(selected), C.float(width), C.float(height), opts.flags(), t)
		})
	})
}

// AddListbox adds a list box of choices (1 to 256 strings of 1 to 256 bytes) as a block. selected holds the
// indexes of the chosen choices (none if empty); a negative index is a *Error with code -3, and an index past
// the choices, or several indexes without MultiSelect, is reported by Render (code -4). Errors as for
// AddTextField.
func (d *Document) AddListbox(name string, choices []string, selected []int, width, height float32, opts FieldOptions) error {
	sel := make([]int32, len(selected))
	for i, s := range selected {
		if s < 0 || s > math.MaxInt32 {
			return &Error{Code: errArg, Message: "selected must be option indexes"}
		}
		sel[i] = int32(s)
	}
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		arr, free, err := cStrings(choices)
		if err != nil {
			return err
		}
		defer free()
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		var selp *C.int32_t
		if len(sel) > 0 {
			selp = (*C.int32_t)(unsafe.Pointer(&sel[0]))
		}
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_listbox(h, n, arr, C.size_t(len(choices)), selp, C.size_t(len(sel)), C.float(width), C.float(height), opts.flags(), t)
		})
	})
}

// AddPushButton adds a push button labelled caption as a block, width by height points. action is what a click
// does; target is the URL (ButtonSubmit) or URI (ButtonURI) it uses, and must be nil for ButtonNone and
// ButtonReset. An unexpected target is a *Error with code -3; a missing one is code -1, the C ABI's null argument.
// Errors as for AddTextField.
func (d *Document) AddPushButton(name, caption string, action ButtonAction, target *string, width, height float32, opts FieldOptions) error {
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		c, err := cString(caption, "caption")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(c))
		var tg *C.char
		if target != nil {
			tg, err = cString(*target, "target")
			if err != nil {
				return err
			}
			defer C.free(unsafe.Pointer(tg))
		}
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_push_button(h, n, c, C.int32_t(action), tg, C.float(width), C.float(height), opts.flags(), t)
		})
	})
}

// AddSignatureField adds an unsigned signature field as a block, width by height points. Errors as for
// AddTextField.
func (d *Document) AddSignatureField(name string, width, height float32, opts FieldOptions) error {
	return d.use(func(h *C.PdfgenDoc) error {
		n, err := cString(name, "field name")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(n))
		t, err := optCString(opts.Tooltip, "tooltip")
		if err != nil {
			return err
		}
		defer C.free(unsafe.Pointer(t))
		return call(func() C.int32_t {
			return C.pdfgen_doc_add_signature_field(h, n, C.float(width), C.float(height), opts.flags(), t)
		})
	})
}

// Render lays out the document and returns the PDF bytes.
func (d *Document) Render() ([]byte, error) {
	var pdf []byte
	err := d.use(func(h *C.PdfgenDoc) error {
		var data *C.uint8_t
		var n C.size_t
		if err := call(func() C.int32_t { return C.pdfgen_doc_render(h, &data, &n) }); err != nil {
			return err
		}
		defer C.pdfgen_buffer_free(data, n)
		if uint64(n) > uint64(math.MaxInt) {
			return fmt.Errorf("pdfgen: rendered output of %d bytes does not fit in a Go slice", uint64(n))
		}
		pdf = make([]byte, int(n))
		copy(pdf, unsafe.Slice((*byte)(unsafe.Pointer(data)), int(n)))
		return nil
	})
	if err != nil {
		return nil, err
	}
	return pdf, nil
}

// Save renders the document and writes it to path.
func (d *Document) Save(path string) error {
	pdf, err := d.Render()
	if err != nil {
		return err
	}
	return os.WriteFile(path, pdf, 0o644)
}
