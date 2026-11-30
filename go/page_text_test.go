package pdfgen_test

import (
	"math"
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

// pageTextRender adds three pages of text to d, writes the PDF to test-output/ (qpdf --check must pass) and
// returns it with every stream decompressed, as text.
func pageTextRender(t *testing.T, d *pdfgen.Document, name string) string {
	t.Helper()
	must(t, d.AddText("Page one body", pdfgen.Helvetica, 12))
	must(t, d.AddPageBreak())
	must(t, d.AddText("Page two body", pdfgen.Helvetica, 12))
	must(t, d.AddPageBreak())
	must(t, d.AddText("Page three body", pdfgen.Helvetica, 12))
	pdf, err := d.Render()
	must(t, err)
	path := checked(t, name, pdf)
	if n := pageCount(t, path); n != 3 {
		t.Errorf("pages = %d, want 3", n)
	}
	return qdf(t, path)
}

func TestPageTextHeaderFooterPlaceholders(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, "Quarterly report"))
	must(t, d.SetPageText(pdfgen.PageSlotHeaderRight, "Page {page}"))
	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "{page} of {pages} {{braces}}"))
	must(t, d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.Courier, 8))
	out := pageTextRender(t, d, "page-text-placeholders.pdf")
	contains(t, out, "(Quarterly report)")
	for _, s := range []string{"(Page 1)", "(Page 2)", "(Page 3)", "(1 of 3 {braces})", "(2 of 3 {braces})", "(3 of 3 {braces})"} {
		contains(t, out, s)
	}
	notContains(t, out, "{page}")
	notContains(t, out, "{pages}")
}

func TestPageTextAllSlots(t *testing.T) {
	d := newDoc(t)
	texts := []struct {
		slot pdfgen.PageSlot
		text string
	}{
		{pdfgen.PageSlotHeaderLeft, "HL"},
		{pdfgen.PageSlotHeaderCenter, "HC"},
		{pdfgen.PageSlotHeaderRight, "HR"},
		{pdfgen.PageSlotFooterLeft, "FL"},
		{pdfgen.PageSlotFooterCenter, "FC"},
		{pdfgen.PageSlotFooterRight, "FR"},
	}
	for _, c := range texts {
		must(t, d.SetPageText(c.slot, c.text))
	}
	out := pageTextRender(t, d, "page-text-all-slots.pdf")
	for _, c := range texts {
		contains(t, out, "("+c.text+")")
	}
}

func TestPageTextNumberingSkipFirstPage(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "No. {page}/{pages}"))
	must(t, d.SetPageNumbering(10, true))
	out := pageTextRender(t, d, "page-text-skip-first.pdf")
	// The skipped first page still counts: the numbers are 10 to 12 and the first page shows none.
	notContains(t, out, "(No. 10/12)")
	contains(t, out, "(No. 11/12)")
	contains(t, out, "(No. 12/12)")
}

func TestPageTextNumberingStartWithoutSkip(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderCenter, "{page}"))
	must(t, d.SetPageNumbering(5, false))
	out := pageTextRender(t, d, "page-text-first-number.pdf")
	for _, s := range []string{"(5)", "(6)", "(7)"} {
		contains(t, out, s)
	}
}

func TestPageTextClearWithEmptyString(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, "Gone"))
	must(t, d.SetPageText(pdfgen.PageSlotFooterLeft, "Stays"))
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, ""))
	out := pageTextRender(t, d, "page-text-clear.pdf")
	notContains(t, out, "(Gone)")
	contains(t, out, "(Stays)")
}

func TestPageTextDefaultIsUnchanged(t *testing.T) {
	plain := render(t, func(d *pdfgen.Document) { must(t, d.AddText("Body", pdfgen.Helvetica, 12)) })
	styled := render(t, func(d *pdfgen.Document) {
		must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "x"))
		must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, ""))
		must(t, d.AddText("Body", pdfgen.Helvetica, 12))
	})
	if string(plain) != string(styled) {
		t.Error("a cleared slot changed the output")
	}
}

func TestPageTextRejectedValues(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "Keep {page}"))
	wantError(t, d.SetPageText(pdfgen.PageSlot(6), "x"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlot(-1), "x"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "{bad}"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "stray {"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "stray }"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "bad\x01text"), -3, "")
	wantError(t, d.SetPageText(pdfgen.PageSlotFooterCenter, strings.Repeat("a", 1025)), -3, "")
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, strings.Repeat("a", 1024)))
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, ""))

	// A NUL is rejected in Go, before the native call, with a plain error.
	err := d.SetPageText(pdfgen.PageSlotFooterCenter, "a\x00b")
	if err == nil {
		t.Fatal("NUL accepted")
	}
	if _, ok := err.(*pdfgen.Error); ok {
		t.Errorf("NUL error is a *pdfgen.Error: %v", err)
	}

	// The rejected calls left the old text in place.
	out := pageTextRender(t, d, "page-text-rejected-keeps-old.pdf")
	contains(t, out, "(Keep 1)")
	contains(t, out, "(Keep 3)")
}

func TestPageTextOverlapFailsRender(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, strings.Repeat("W", 100)))
	must(t, d.SetPageText(pdfgen.PageSlotHeaderCenter, strings.Repeat("W", 100)))
	must(t, d.AddText("Body", pdfgen.Helvetica, 12))
	_, err := d.Render()
	wantError(t, err, -4, "")
}

func TestPageBandStyle(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderLeft, "Head"))
	must(t, d.SetPageText(pdfgen.PageSlotFooterLeft, "Foot"))
	must(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.HelveticaBold, 1))
	must(t, d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.CourierBold, 20))
	out := pageTextRender(t, d, "page-band-style.pdf")
	contains(t, out, "/BaseFont /Helvetica-Bold")
	contains(t, out, "/BaseFont /Courier-Bold")
	contains(t, out, "(Head)")
	contains(t, out, "(Foot)")
}

func TestPageBandStyleRejectedValues(t *testing.T) {
	d := newDoc(t)
	wantError(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Helvetica, 0), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Helvetica, 0.9), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Helvetica, 20.1), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Helvetica, float32(math.NaN())), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.Band(2), pdfgen.Helvetica, 9), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.Band(-1), pdfgen.Helvetica, 9), -3, "")
	wantError(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Font(99), 9), -3, "")
	must(t, d.SetPageBandStyle(pdfgen.BandHeader, pdfgen.Helvetica, 1))
	must(t, d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.Helvetica, 20))
}

func TestPageBandStyleWithCustomFont(t *testing.T) {
	ttf := loadFont(t)
	d := newDoc(t)
	f, err := d.AddFont(ttf)
	must(t, err)
	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "{page}"))
	must(t, d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.Helvetica, 9))
	must(t, d.SetPageBandStyleWithFont(pdfgen.BandFooter, f, 10))
	must(t, d.AddText("Page one body", pdfgen.Helvetica, 12))
	pdf, err := d.Render()
	must(t, err)
	// Type0 PDFs stay out of test-output/: the Arlington check cannot validate them yet.
	contains(t, checkedTemp(t, pdf), "/Subtype /Type0")

	wantError(t, d.SetPageBandStyleWithFont(pdfgen.BandFooter, f, 0), -3, "")
	if err := d.SetPageBandStyleWithFont(pdfgen.BandFooter, nil, 9); err == nil {
		t.Error("nil font accepted")
	}
	other := newDoc(t)
	err = other.SetPageBandStyleWithFont(pdfgen.BandFooter, f, 9)
	if err == nil {
		t.Fatal("font from another document accepted")
	}
	if _, ok := err.(*pdfgen.Error); ok {
		t.Errorf("foreign font error is a *pdfgen.Error: %v", err)
	}
}

func TestPageNumberingLimits(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageNumbering(0, false))
	must(t, d.SetPageNumbering(1, false))
	must(t, d.SetPageNumbering(1000000, true))
	wantError(t, d.SetPageNumbering(1000001, false), -3, "")
	wantError(t, d.SetPageNumbering(^uint32(0), false), -3, "")
}

func TestPageNumberingRejectedKeepsOldValues(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPageText(pdfgen.PageSlotHeaderCenter, "n{page}"))
	must(t, d.SetPageNumbering(20, false))
	wantError(t, d.SetPageNumbering(1000001, true), -3, "")
	out := pageTextRender(t, d, "page-numbering-keeps-old.pdf")
	for _, s := range []string{"(n20)", "(n21)", "(n22)"} {
		contains(t, out, s)
	}
}

func TestPageTextClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	if err := d.SetPageText(pdfgen.PageSlotFooterLeft, "x"); err != pdfgen.ErrClosed {
		t.Errorf("SetPageText after Close = %v, want ErrClosed", err)
	}
	if err := d.SetPageBandStyle(pdfgen.BandFooter, pdfgen.Helvetica, 9); err != pdfgen.ErrClosed {
		t.Errorf("SetPageBandStyle after Close = %v, want ErrClosed", err)
	}
	if err := d.SetPageNumbering(1, false); err != pdfgen.ErrClosed {
		t.Errorf("SetPageNumbering after Close = %v, want ErrClosed", err)
	}
}
