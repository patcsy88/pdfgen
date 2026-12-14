package pdfgen_test

import (
	"errors"
	"math"
	"testing"
	"time"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

func near(t *testing.T, got, want float32) {
	t.Helper()
	if math.Abs(float64(got-want)) > 0.001 {
		t.Errorf("got %v, want %v", got, want)
	}
}

func TestReadersDefaultsOnNewDocument(t *testing.T) {
	d := newDoc(t)

	page, err := d.GetPage()
	must(t, err)
	if want := (pdfgen.PageSetup{Width: 595, Height: 842, MarginTop: 50, MarginRight: 50, MarginBottom: 50, MarginLeft: 50}); page != want {
		t.Errorf("page = %+v, want %+v", page, want)
	}
	for f := pdfgen.MetadataTitle; f <= pdfgen.MetadataModified; f++ {
		if v, ok, err := d.GetMetadata(f); err != nil || ok || v != "" {
			t.Errorf("metadata %d = %q, %v, %v; want unset", f, v, ok, err)
		}
	}
	for s := pdfgen.PageSlotHeaderLeft; s <= pdfgen.PageSlotFooterRight; s++ {
		if v, ok, err := d.GetPageText(s); err != nil || ok || v != "" {
			t.Errorf("slot %d = %q, %v, %v; want unset", s, v, ok, err)
		}
	}
	for _, b := range []pdfgen.Band{pdfgen.BandHeader, pdfgen.BandFooter} {
		st, err := d.GetPageBandStyle(b)
		must(t, err)
		if st.Font != pdfgen.Helvetica || st.CustomFont != nil || st.Size != 9 {
			t.Errorf("band %d style = %+v", b, st)
		}
	}
	if n, err := d.GetPageNumbering(); err != nil || n != (pdfgen.PageNumbering{FirstPageNumber: 1}) {
		t.Errorf("numbering = %+v, %v", n, err)
	}
	if a, err := d.GetPdfa(); err != nil || a != pdfgen.PdfaOff {
		t.Errorf("pdfa = %v, %v", a, err)
	}
	if u, err := d.GetPdfUa(); err != nil || u != pdfgen.PdfUaOff {
		t.Errorf("pdfua = %v, %v", u, err)
	}
	if e, err := d.GetEncryption(); err != nil || e != (pdfgen.EncryptionInfo{}) {
		t.Errorf("encryption = %+v, %v", e, err)
	}
	if _, ok, err := d.GetCreated(); err != nil || ok {
		t.Errorf("created = %v, %v", ok, err)
	}
	if _, ok, err := d.GetModified(); err != nil || ok {
		t.Errorf("modified = %v, %v", ok, err)
	}
}

func TestReadersReturnWhatTheSettersSet(t *testing.T) {
	d := newDoc(t)

	must(t, d.SetPage(300, 400, 10, 20, 30, 40))
	page, err := d.GetPage()
	must(t, err)
	if want := (pdfgen.PageSetup{Width: 300, Height: 400, MarginTop: 10, MarginRight: 20, MarginBottom: 30, MarginLeft: 40}); page != want {
		t.Errorf("page = %+v, want %+v", page, want)
	}

	title := "Gr\u00fc\u00dfe \U0001F600 \u4e2d\nline two"
	must(t, d.SetMetadata(pdfgen.MetadataTitle, title))
	if v, ok, err := d.GetMetadata(pdfgen.MetadataTitle); err != nil || !ok || v != title {
		t.Errorf("title = %q, %v, %v", v, ok, err)
	}
	// Setting one field leaves the others unset; clearing makes it unset again.
	if _, ok, _ := d.GetMetadata(pdfgen.MetadataAuthor); ok {
		t.Error("author reads as set")
	}
	must(t, d.SetMetadata(pdfgen.MetadataTitle, ""))
	if _, ok, _ := d.GetMetadata(pdfgen.MetadataTitle); ok {
		t.Error("cleared title reads as set")
	}

	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "Page {page} of {pages} {{x}}"))
	if v, ok, err := d.GetPageText(pdfgen.PageSlotFooterCenter); err != nil || !ok || v != "Page {page} of {pages} {{x}}" {
		t.Errorf("footer = %q, %v, %v", v, ok, err)
	}
	if _, ok, _ := d.GetPageText(pdfgen.PageSlotHeaderLeft); ok {
		t.Error("other slot reads as set")
	}

	must(t, d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.CourierBold, 14))
	st, err := d.GetPageBandStyle(pdfgen.BandFooter)
	must(t, err)
	if st.Font != pdfgen.CourierBold || st.CustomFont != nil || st.Size != 14 {
		t.Errorf("footer style = %+v", st)
	}
	if st, _ := d.GetPageBandStyle(pdfgen.BandHeader); st.Font != pdfgen.Helvetica || st.Size != 9 {
		t.Errorf("header style changed: %+v", st)
	}

	must(t, d.SetPageNumbering(7, true))
	if n, err := d.GetPageNumbering(); err != nil || n != (pdfgen.PageNumbering{FirstPageNumber: 7, SkipFirstPage: true}) {
		t.Errorf("numbering = %+v, %v", n, err)
	}

	must(t, d.SetPdfa(pdfgen.PdfaA4))
	must(t, d.SetPdfUa(pdfgen.PdfUa2))
	if a, _ := d.GetPdfa(); a != pdfgen.PdfaA4 {
		t.Errorf("pdfa = %v", a)
	}
	if u, _ := d.GetPdfUa(); u != pdfgen.PdfUa2 {
		t.Errorf("pdfua = %v", u)
	}
}

func TestReadersBandStyleWithAddedFont(t *testing.T) {
	d := newDoc(t)
	f, err := d.AddFont(loadFont(t))
	must(t, err)
	must(t, d.SetPageBandStyleWithFont(pdfgen.BandHeader, f, 11))
	st, err := d.GetPageBandStyle(pdfgen.BandHeader)
	must(t, err)
	if st.CustomFont == nil || st.Size != 11 {
		t.Fatalf("header style = %+v", st)
	}
	name, err := d.FontNameWithFont(st.CustomFont)
	must(t, err)
	if name != "PdfgenTest-Regular" {
		t.Errorf("name = %q", name)
	}
	// The returned font is usable as the one that was added.
	must(t, d.SetPageBandStyleWithFont(pdfgen.BandFooter, st.CustomFont, 8))
	if w, err := d.TextWidthWithFont("ABC", st.CustomFont, 10); err != nil {
		t.Error(err)
	} else {
		near(t, w, 19.5)
	}
}

func TestReadersDatesKeepOffset(t *testing.T) {
	d := newDoc(t)
	plus8 := time.FixedZone("", 8*3600)
	want := time.Date(2026, 11, 29, 14, 45, 26, 0, plus8)
	must(t, d.SetCreated(want))
	got, ok, err := d.GetCreated()
	must(t, err)
	if !ok || !got.Equal(want) {
		t.Fatalf("created = %v, %v", got, ok)
	}
	if _, off := got.Zone(); off != 8*3600 {
		t.Errorf("offset = %d, want 28800", off)
	}
	if v, _, _ := d.GetMetadata(pdfgen.MetadataCreated); v != "2026-11-29T14:45:26+08:00" {
		t.Errorf("raw = %q", v)
	}

	must(t, d.SetModified(time.Date(2026, 1, 2, 3, 4, 5, 0, time.FixedZone("", -(5*3600+30*60)))))
	got, ok, err = d.GetModified()
	must(t, err)
	if _, off := got.Zone(); !ok || off != -(5*3600+30*60) || got.Hour() != 3 {
		t.Errorf("modified = %v, %v", got, ok)
	}

	// +00:00 reads back as UTC.
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-01-02T03:04:05+00:00"))
	got, _, _ = d.GetCreated()
	if _, off := got.Zone(); off != 0 || got.Hour() != 3 {
		t.Errorf("utc created = %v", got)
	}
}

func TestClearDates(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Kept"))
	must(t, d.SetCreated(time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)))
	must(t, d.SetModified(time.Date(2026, 1, 2, 3, 4, 6, 0, time.UTC)))
	must(t, d.ClearCreated())
	if _, ok, err := d.GetCreated(); err != nil || ok {
		t.Errorf("cleared created reads as set: %v, %v", ok, err)
	}
	if _, ok, _ := d.GetModified(); !ok {
		t.Error("ClearCreated cleared the modified date")
	}
	must(t, d.ClearModified())
	if _, ok, err := d.GetModified(); err != nil || ok {
		t.Errorf("cleared modified reads as set: %v, %v", ok, err)
	}
	// Clearing a date that was never set is fine.
	must(t, d.ClearCreated())

	pdf := metaRender(t, d, "readers-clear-dates.pdf")
	contains(t, pdf, ">Kept<")
	for _, s := range []string{"/CreationDate", "/ModDate", "<xmp:CreateDate>", "<xmp:ModifyDate>"} {
		notContains(t, pdf, s)
	}
}

func TestReadEncryptionLevelAndPermissionsButNoPasswords(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetEncryption("user-pw", "owner-pw", pdfgen.PermPrint, pdfgen.PermCopy))
	e, err := d.GetEncryption()
	must(t, err)
	if !e.Enabled || e.Permissions != pdfgen.PermPrint|pdfgen.PermCopy {
		t.Errorf("encryption = %+v", e)
	}

	// A refused call leaves the previous values.
	wantError(t, d.SetEncryption("", ""), -4, "")
	if e2, _ := d.GetEncryption(); e2 != e {
		t.Errorf("after refused set: %+v, want %+v", e2, e)
	}

	// The sum reads back as passed.
	must(t, d.SetEncryption("u", "o", pdfgen.PermAll))
	if e, _ := d.GetEncryption(); !e.Enabled || e.Permissions != pdfgen.PermAll {
		t.Errorf("all: %+v", e)
	}
	must(t, d.SetEncryption("u", "o", pdfgen.Permission(0)))
	if e, _ := d.GetEncryption(); !e.Enabled || e.Permissions != 0 {
		t.Errorf("none: %+v", e)
	}

	must(t, d.ClearEncryption())
	if e, _ := d.GetEncryption(); e != (pdfgen.EncryptionInfo{}) {
		t.Errorf("after clear: %+v", e)
	}
}

func TestFontNamesAndTextWidth(t *testing.T) {
	d := newDoc(t)
	for font, want := range map[pdfgen.Font]string{
		pdfgen.Helvetica: "Helvetica", pdfgen.HelveticaBold: "Helvetica-Bold",
		pdfgen.Courier: "Courier", pdfgen.CourierBold: "Courier-Bold",
	} {
		if got, err := d.FontName(font); err != nil || got != want {
			t.Errorf("FontName(%d) = %q, %v; want %q", font, got, err, want)
		}
	}

	w, err := d.TextWidth("Hello", pdfgen.Helvetica, 12)
	must(t, err)
	near(t, w, 27.336)
	w, _ = d.TextWidth("Hello", pdfgen.HelveticaBold, 10)
	near(t, w, 24.45)
	w, _ = d.TextWidth("", pdfgen.Helvetica, 12)
	near(t, w, 0)

	// Characters outside WinAnsi are measured as the "?" that is drawn: 556 in Helvetica, 611 in bold, once per character.
	q, _ := d.TextWidth("?", pdfgen.Helvetica, 1000)
	near(t, q, 556)
	for _, c := range []string{"\u20ac", "\u4e2d", "\u0416", "\U0001F600", "\n"} {
		w, err := d.TextWidth(c, pdfgen.Helvetica, 1000)
		must(t, err)
		near(t, w, q)
	}
	w, _ = d.TextWidth("\u4e2d\u0416", pdfgen.HelveticaBold, 1000)
	near(t, w, 1222)

	f, err := d.AddFont(loadFont(t))
	must(t, err)
	if name, err := d.FontNameWithFont(f); err != nil || name != "PdfgenTest-Regular" {
		t.Errorf("added font name = %q, %v", name, err)
	}
	// Fixture advances: A 600, B 650, C 700, space 300, W 1000, i 100, zhe 800, zhong 1000, glyph 0 500.
	for _, c := range []struct {
		text string
		size float32
		want float32
	}{{"ABC", 10, 19.5}, {"A W i", 1000, 2300}, {"\u0416\u4e2d", 1000, 1800}, {"AZ", 10, 11}} {
		w, err := d.TextWidthWithFont(c.text, f, c.size)
		must(t, err)
		near(t, w, c.want)
	}
}

func TestReaderErrors(t *testing.T) {
	d := newDoc(t)
	other := newDoc(t)
	foreign, err := other.AddFont(loadFont(t))
	must(t, err)

	// Invalid enum values are refused by the native library.
	_, _, err = d.GetMetadata(pdfgen.MetadataField(9))
	wantError(t, err, -3, "")
	_, _, err = d.GetMetadata(pdfgen.MetadataField(-1))
	wantError(t, err, -3, "")
	_, _, err = d.GetPageText(pdfgen.PageSlot(6))
	wantError(t, err, -3, "")
	_, err = d.GetPageBandStyle(pdfgen.Band(2))
	wantError(t, err, -3, "")
	_, err = d.FontName(pdfgen.Font(99))
	wantError(t, err, -3, "")
	_, err = d.TextWidth("x", pdfgen.Font(-1), 12)
	wantError(t, err, -3, "")
	for _, size := range []float32{0, -1, float32(math.NaN()), float32(math.Inf(1))} {
		_, err = d.TextWidth("x", pdfgen.Helvetica, size)
		wantError(t, err, -3, "")
	}
	_, err = d.TextWidth("x", pdfgen.Helvetica, math.MaxFloat32)
	wantError(t, err, -3, "")
	_, err = d.TextWidth("a\x00b", pdfgen.Helvetica, 12)
	if err == nil {
		t.Error("NUL in text was accepted")
	}
	var perr *pdfgen.Error
	if errors.As(err, &perr) {
		t.Errorf("NUL check should be a plain error, got %v", err)
	}
	_, err = d.TextWidth("a\xffb", pdfgen.Helvetica, 12)
	wantError(t, err, -2, "")

	// A font from another document is rejected before any native call.
	if _, err := d.FontNameWithFont(foreign); err == nil {
		t.Error("FontNameWithFont accepted a foreign font")
	}
	if _, err := d.TextWidthWithFont("A", foreign, 10); err == nil {
		t.Error("TextWidthWithFont accepted a foreign font")
	}
	if _, err := d.FontNameWithFont(nil); err == nil {
		t.Error("FontNameWithFont accepted nil")
	}

	// Every reader on a closed document is ErrClosed.
	closed, err := pdfgen.NewDocument()
	must(t, err)
	f, err := closed.AddFont(loadFont(t))
	must(t, err)
	closed.Close()
	checks := map[string]error{}
	_, checks["GetPage"] = closed.GetPage()
	_, _, checks["GetMetadata"] = closed.GetMetadata(pdfgen.MetadataTitle)
	_, _, checks["GetCreated"] = closed.GetCreated()
	_, _, checks["GetModified"] = closed.GetModified()
	_, _, checks["GetPageText"] = closed.GetPageText(pdfgen.PageSlotHeaderLeft)
	_, checks["GetPageBandStyle"] = closed.GetPageBandStyle(pdfgen.BandHeader)
	_, checks["GetPageNumbering"] = closed.GetPageNumbering()
	_, checks["GetPdfa"] = closed.GetPdfa()
	_, checks["GetPdfUa"] = closed.GetPdfUa()
	_, checks["GetEncryption"] = closed.GetEncryption()
	_, checks["FontName"] = closed.FontName(pdfgen.Helvetica)
	_, checks["FontNameWithFont"] = closed.FontNameWithFont(f)
	_, checks["TextWidth"] = closed.TextWidth("x", pdfgen.Helvetica, 12)
	_, checks["TextWidthWithFont"] = closed.TextWidthWithFont("x", f, 12)
	checks["ClearCreated"] = closed.ClearCreated()
	checks["ClearModified"] = closed.ClearModified()
	for name, err := range checks {
		if !errors.Is(err, pdfgen.ErrClosed) {
			t.Errorf("%s on a closed document: %v, want ErrClosed", name, err)
		}
	}
}
