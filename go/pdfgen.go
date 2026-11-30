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
#include <stdint.h>
#include <stdlib.h>

// The repository has no generated header; these mirror ffi/src/lib.rs. Pointer parameters are declared
// without const because cgo converts Go pointer types to the non-const C type.
typedef struct PdfgenDoc PdfgenDoc;
typedef struct PdfgenTable PdfgenTable;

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
int32_t pdfgen_doc_get_limit(PdfgenDoc* doc, int32_t limit, size_t* out_value);
int32_t pdfgen_doc_add_page_break(PdfgenDoc* doc);
int32_t pdfgen_doc_add_image_raw(PdfgenDoc* doc, uint32_t width, uint32_t height, uint32_t channels,
	uint8_t* data, size_t len, float width_pt);
int32_t pdfgen_doc_add_image_jpeg(PdfgenDoc* doc, uint8_t* data, size_t len, float width_pt);
PdfgenTable* pdfgen_table_new(float* widths, size_t ncols, float font_size);
void pdfgen_table_free(PdfgenTable* t);
int32_t pdfgen_table_set_header(PdfgenTable* t, char** cells, size_t n);
int32_t pdfgen_table_add_row(PdfgenTable* t, char** cells, size_t n);
int32_t pdfgen_doc_add_table(PdfgenDoc* doc, PdfgenTable* t);
int32_t pdfgen_doc_add_anchor(PdfgenDoc* doc, char* name);
int32_t pdfgen_doc_add_bookmark(PdfgenDoc* doc, char* title, int32_t level);
int32_t pdfgen_doc_link_last(PdfgenDoc* doc, int32_t kind, char* target);
int32_t pdfgen_doc_render(PdfgenDoc* doc, uint8_t** out_data, size_t* out_len);
void pdfgen_buffer_free(uint8_t* data, size_t len);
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

// Font selects one of the four built-in faces. The values match the C ABI font codes.
type Font int32

const (
	Helvetica Font = iota
	HelveticaBold
	Courier
	CourierBold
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

// Error codes reported by the native library.
const (
	errArg  = -3
	errCore = -4
)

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

// SetLimit sets one limit of the document to value, which must lie between the limit's lowest value and its
// default (see the Limit constants). The default is also the highest value, so no value above it is accepted.
// Call it before AddFont: the font limits and the content-bytes limit apply when a font is added; pages,
// columns and content bytes apply when the document is rendered, where exceeding one makes Render fail. An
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
// There is no getter: the caller knows what it set. Set metadata before Render; it is written then. The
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

// SetCreated sets the creation date of the document from t, or clears it when t is the zero time.Time
// (t.IsZero(); the one instant 0001-01-01T00:00:00Z therefore cannot be set, use SetMetadata with
// MetadataCreated for that). It is written with t's own offset ("+HH:MM" or "-HH:MM"), or as "Z" when the
// offset is zero; use t.UTC() to write UTC. Fractional seconds are truncated, not rounded. An offset with a
// seconds part (e.g. +05:30:15) is cut toward zero to whole minutes (+05:30) and the local time is
// recomputed, so the instant is preserved (as in the Java binding). Years outside 1 to 9999 are not
// special-cased: the native library rejects them with a *Error with code -3, and the old date stays.
// There is no getter; set it before Render. See SetMetadata for the other rules.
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
// There is no getter. Set the text before Render. An unknown slot or a rejected text is a *Error with code
// -3, invalid UTF-8 is a *Error with code -2, and the old text stays. A text that contains a NUL character
// is rejected before any native call with a plain error (not a *Error), like the other argument checks
// made in Go, and the old text stays. Render fails with a *Error with code -4 if the slots of a band
// overlap on some page or one is wider than 495 pt.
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

// AddTable copies the table into the document; the caller still owns t.
func (d *Document) AddTable(t *Table) error {
	// Lock order is always document, then table; nothing locks them the other way round.
	return d.use(func(dh *C.PdfgenDoc) error {
		return t.use(func(th *C.PdfgenTable) error {
			return call(func() C.int32_t { return C.pdfgen_doc_add_table(dh, th) })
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

// LinkLastToURI makes the most recently added text or image block a link to uri: all of it is clickable.
// uri is 1 to 2048 bytes of printable ASCII (percent-encode a space or a non-ASCII character) with an
// allowed scheme. A rejected uri, no block, a last block that is not text or an image, or one that is
// already a link is a *Error with code -3 whose message says why; the document is unchanged.
func (d *Document) LinkLastToURI(uri string) error {
	return d.linkLast(0, uri, "uri")
}

// LinkLastToAnchor makes the most recently added text or image block a link to the anchor name, added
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
