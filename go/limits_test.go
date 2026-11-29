package pdfgen_test

import (
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

// limitCeilings are the defaults, which are also the highest values.
var limitCeilings = map[pdfgen.Limit]uint64{
	pdfgen.LimitPages:         10000,
	pdfgen.LimitContentBytes:  268435456,
	pdfgen.LimitColumns:       256,
	pdfgen.LimitFonts:         64,
	pdfgen.LimitFontFileBytes: 16777216,
}

func newDoc(t *testing.T) *pdfgen.Document {
	t.Helper()
	d, err := pdfgen.NewDocument()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(d.Close)
	return d
}

func getLimit(t *testing.T, d *pdfgen.Document, limit pdfgen.Limit) uint64 {
	t.Helper()
	v, err := d.GetLimit(limit)
	must(t, err)
	return v
}

func TestLimitDefaultsAreCeilings(t *testing.T) {
	d := newDoc(t)
	for limit, want := range limitCeilings {
		if got := getLimit(t, d, limit); got != want {
			t.Errorf("limit %d default = %d, want %d", limit, got, want)
		}
	}
}

func TestLimitSetGetRoundTrip(t *testing.T) {
	d := newDoc(t)
	values := map[pdfgen.Limit]uint64{
		pdfgen.LimitPages:         5,
		pdfgen.LimitContentBytes:  1 << 20,
		pdfgen.LimitColumns:       8,
		pdfgen.LimitFonts:         2,
		pdfgen.LimitFontFileBytes: 1 << 16,
	}
	for limit, v := range values {
		must(t, d.SetLimit(limit, v))
	}
	for limit, want := range values {
		if got := getLimit(t, d, limit); got != want {
			t.Errorf("limit %d = %d, want %d", limit, got, want)
		}
	}
}

func TestLimitOutOfRangeKeepsOldValue(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetLimit(pdfgen.LimitPages, 7))

	wantError(t, d.SetLimit(pdfgen.LimitPages, 10000+1), -3, "")
	must(t, d.SetLimit(pdfgen.LimitPages, 8)) // within the range, so raising towards the ceiling is allowed
	must(t, d.SetLimit(pdfgen.LimitPages, 7))
	wantError(t, d.SetLimit(pdfgen.LimitPages, 0), -3, "")
	if got := getLimit(t, d, pdfgen.LimitPages); got != 7 {
		t.Errorf("pages after rejected sets = %d, want 7", got)
	}

	for limit, ceiling := range limitCeilings {
		if limit == pdfgen.LimitPages {
			continue
		}
		wantError(t, d.SetLimit(limit, ceiling+1), -3, "")
		if got := getLimit(t, d, limit); got != ceiling {
			t.Errorf("limit %d after rejected set = %d, want %d", limit, got, ceiling)
		}
	}
}

func TestLimitUnknownID(t *testing.T) {
	d := newDoc(t)
	wantError(t, d.SetLimit(pdfgen.Limit(99), 1), -3, "")
	wantError(t, d.SetLimit(pdfgen.Limit(-1), 1), -3, "")
	_, err := d.GetLimit(pdfgen.Limit(99))
	wantError(t, err, -3, "")
}

func TestLimitPagesFailsRender(t *testing.T) {
	two := newDoc(t)
	must(t, two.SetLimit(pdfgen.LimitPages, 1))
	must(t, two.AddText("page one", pdfgen.Helvetica, 12))
	must(t, two.AddPageBreak())
	must(t, two.AddText("page two", pdfgen.Helvetica, 12))
	pdf, err := two.Render()
	wantError(t, err, -4, "")
	if pdf != nil {
		t.Errorf("Render returned %d bytes with an error", len(pdf))
	}

	one := newDoc(t)
	must(t, one.SetLimit(pdfgen.LimitPages, 1))
	must(t, one.AddText("page one", pdfgen.Helvetica, 12))
	pdf, err = one.Render()
	must(t, err)
	if n := pageCount(t, checked(t, "limit-pages.pdf", pdf)); n != 1 {
		t.Errorf("pages = %d, want 1", n)
	}
}

func TestLimitFontsZeroRejectsAddFont(t *testing.T) {
	ttf := loadFont(t)
	d := newDoc(t)
	must(t, d.SetLimit(pdfgen.LimitFonts, 0))
	_, err := d.AddFont(ttf)
	wantError(t, err, -4, "")
}

func TestLimitFontsBelowAddedFontsRejected(t *testing.T) {
	ttf := loadFont(t)
	d := newDoc(t)
	_, err := d.AddFont(ttf)
	must(t, err)
	wantError(t, d.SetLimit(pdfgen.LimitFonts, 0), -3, "")
	if got := getLimit(t, d, pdfgen.LimitFonts); got != 64 {
		t.Errorf("fonts after rejected set = %d, want 64", got)
	}
}

func TestLimitColumnsFailsRender(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetLimit(pdfgen.LimitColumns, 2))
	tb, err := pdfgen.NewTable([]float32{100, 100, 100}, 10)
	must(t, err)
	t.Cleanup(tb.Close)
	must(t, tb.AddRow("a", "b", "c"))
	must(t, d.AddTable(tb))
	pdf, err := d.Render()
	wantError(t, err, -4, "")
	if pdf != nil {
		t.Errorf("Render returned %d bytes with an error", len(pdf))
	}

	ok := newDoc(t)
	must(t, ok.SetLimit(pdfgen.LimitColumns, 3))
	must(t, ok.AddTable(tb))
	pdf, err = ok.Render()
	must(t, err)
	checked(t, "limit-columns.pdf", pdf)
}

func TestLimitContentBytesFailsRender(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetLimit(pdfgen.LimitContentBytes, 1))
	must(t, d.AddText("some page content", pdfgen.Helvetica, 12))
	pdf, err := d.Render()
	wantError(t, err, -4, "")
	if pdf != nil {
		t.Errorf("Render returned %d bytes with an error", len(pdf))
	}

	ok := newDoc(t)
	must(t, ok.SetLimit(pdfgen.LimitContentBytes, 1<<20))
	must(t, ok.AddText("some page content", pdfgen.Helvetica, 12))
	pdf, err = ok.Render()
	must(t, err)
	checked(t, "limit-content-bytes.pdf", pdf)
}

func TestLimitContentBytesBelowHeldFontsRejected(t *testing.T) {
	ttf := loadFont(t)
	d := newDoc(t)
	_, err := d.AddFont(ttf)
	must(t, err)
	wantError(t, d.SetLimit(pdfgen.LimitContentBytes, uint64(len(ttf)-1)), -3, "")
	if got := getLimit(t, d, pdfgen.LimitContentBytes); got != limitCeilings[pdfgen.LimitContentBytes] {
		t.Errorf("content bytes after rejected set = %d, want %d", got, limitCeilings[pdfgen.LimitContentBytes])
	}
	must(t, d.SetLimit(pdfgen.LimitContentBytes, uint64(len(ttf)))) // exactly the held bytes still fits
}

func TestLimitFontFileBytesRejectsLargeFont(t *testing.T) {
	ttf := loadFont(t)
	d := newDoc(t)
	must(t, d.SetLimit(pdfgen.LimitFontFileBytes, uint64(len(ttf)-1)))
	_, err := d.AddFont(ttf)
	wantError(t, err, -4, "")
}

func TestLimitClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	if err != nil {
		t.Fatal(err)
	}
	d.Close()
	if err := d.SetLimit(pdfgen.LimitPages, 1); err != pdfgen.ErrClosed {
		t.Errorf("SetLimit after Close = %v, want ErrClosed", err)
	}
	if _, err := d.GetLimit(pdfgen.LimitPages); err != pdfgen.ErrClosed {
		t.Errorf("GetLimit after Close = %v, want ErrClosed", err)
	}
}
