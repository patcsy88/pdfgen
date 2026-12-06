package pdfgen_test

import (
	"math"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

func TestSetPageLetterWithMargins(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPage(612, 792, 36, 50, 50, 72))
	must(t, d.AddText("body", pdfgen.Helvetica, 12))
	pdf, err := d.Render()
	must(t, err)
	contains(t, string(pdf), "/MediaBox [0 0 612 792]")
	out := qdf(t, checked(t, "page-setup-letter.pdf", pdf))
	// x = left margin, y = page height - top margin - font size.
	contains(t, out, "72.00 744.00 Td")
}

func TestSetPageRejectedValuesKeepOldPage(t *testing.T) {
	nan := float32(math.NaN())
	inf := float32(math.Inf(1))
	bad := []struct {
		name                              string
		width, height                     float32
		marginTop, marginRight, marginBot float32
		marginLeft                        float32
	}{
		{"width below 72", 71, 792, 36, 50, 50, 72},
		{"height above 14400", 612, 14401, 36, 50, 50, 72},
		{"NaN width", nan, 792, 36, 50, 50, 72},
		{"NaN height", 612, nan, 36, 50, 50, 72},
		{"NaN margin", 612, 792, 36, 50, nan, 72},
		{"infinite margin", 612, 792, 36, inf, 50, 72},
		{"negative top margin", 612, 792, -1, 50, 50, 72},
		{"negative left margin", 612, 792, 36, 50, 50, -1},
		{"text area too narrow", 612, 792, 36, 300, 50, 277},
		{"text area too short", 612, 792, 400, 50, 400, 72},
	}
	build := func(d *pdfgen.Document, rejected bool) {
		must(t, d.SetPage(612, 792, 36, 50, 50, 72))
		if rejected {
			for _, c := range bad {
				err := d.SetPage(c.width, c.height, c.marginTop, c.marginRight, c.marginBot, c.marginLeft)
				if err == nil {
					t.Errorf("%s: accepted", c.name)
					continue
				}
				wantError(t, err, -3, "bad dimension")
			}
		}
		must(t, d.AddText("body", pdfgen.Helvetica, 12))
	}
	want := render(t, func(d *pdfgen.Document) { build(d, false) })
	got := render(t, func(d *pdfgen.Document) { build(d, true) })
	if string(want) != string(got) {
		t.Error("rejected SetPage calls changed the page")
	}

	// Rejected on a fresh document: the default page stays.
	plain := render(t, func(d *pdfgen.Document) { must(t, d.AddText("body", pdfgen.Helvetica, 12)) })
	fresh := render(t, func(d *pdfgen.Document) {
		wantError(t, d.SetPage(71, 842, 50, 50, 50, 50), -3, "bad dimension")
		must(t, d.AddText("body", pdfgen.Helvetica, 12))
	})
	if string(plain) != string(fresh) {
		t.Error("a rejected SetPage changed the default page")
	}
}

// Four different margins, so a swapped argument moves the image: it is as wide as the text area
// (612 - 40 - 72 = 500 pt), starts at the left margin and sits below the top margin (792 - 36 - 500 = 256).
func TestSetPageMarginsPlaceImage(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetPage(612, 792, 36, 40, 60, 72))
	must(t, d.AddRawImage(1, 1, 1, []byte{0}, 10000))
	pdf, err := d.Render()
	must(t, err)
	out := qdf(t, checked(t, "page-setup-image.pdf", pdf))
	contains(t, out, "500.00 0 0 500.00 72.00 256.00 cm")
}

func TestSetPageDefaultValuesAreUnchanged(t *testing.T) {
	plain := render(t, func(d *pdfgen.Document) { must(t, d.AddText("body", pdfgen.Helvetica, 12)) })
	explicit := render(t, func(d *pdfgen.Document) {
		must(t, d.SetPage(595, 842, 50, 50, 50, 50))
		must(t, d.AddText("body", pdfgen.Helvetica, 12))
	})
	if string(plain) != string(explicit) {
		t.Error("setting the default page explicitly changed the output")
	}
}

func TestSetPageClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	if err := d.SetPage(612, 792, 36, 50, 50, 72); err != pdfgen.ErrClosed {
		t.Errorf("SetPage after Close = %v, want ErrClosed", err)
	}
}
