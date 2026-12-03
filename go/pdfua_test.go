package pdfgen_test

// PDF/UA-2 (tagged PDF). Tagged files go to the OS temp dir: the Arlington check run over test-output/ has no
// model for a structure tree over CID fonts.

import (
	"bytes"
	"math"
	"math/bits"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

const svgSquare = `<svg viewBox="0 0 10 10"><rect width="5" height="5"/></svg>`

// pdfuaDocument is a PDF/UA-2 document with title, language and the fixture font.
func pdfuaDocument(t *testing.T) (*pdfgen.Document, *pdfgen.CustomFont) {
	t.Helper()
	d := newDoc(t)
	must(t, d.SetPdfUa(pdfgen.PdfUa2))
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "PDF/UA from Go"))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, "en-GB"))
	f, err := d.AddFont(loadFont(t))
	must(t, err)
	return d, f
}

func TestPdfUaFileIsTaggedAndPassesQpdf(t *testing.T) {
	d, font := pdfuaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 18))
	must(t, d.HeadingLast(1))
	must(t, d.AddTextWithFont("DEA BCD", font, 12))
	must(t, d.AddRawImage(4, 4, 3, gradient(4, 4, 3), 50))
	must(t, d.AltLast("A grey gradient"))
	must(t, d.AddSvgString(svgSquare, 50))
	must(t, d.AltLast("A square"))
	must(t, d.AddSvgString(svgSquare, 50))
	must(t, d.ArtifactLast())
	must(t, d.AddTextWithFont("ECA", font, 14))
	must(t, d.HeadingLast(2))
	pdf, err := d.Render()
	must(t, err)
	text := checkedTemp(t, pdf)
	for _, want := range []string{"/StructTreeRoot", "/MarkInfo", "pdfuaid:part", "/Alt (A grey gradient)", "/Alt (A square)", "/Lang (en-GB)"} {
		contains(t, text, want)
	}
	again, err := d.Render()
	must(t, err)
	if !bytes.Equal(pdf, again) {
		t.Error("two renders differ")
	}
}

func TestPdfUaRefusalsNameTheBlock(t *testing.T) {
	// Text in a built-in face.
	d, font := pdfuaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	must(t, d.AddText("built-in", pdfgen.Courier, 12))
	_, err := d.Render()
	wantError(t, err, -4, "block 1 (text)")

	// An image with neither alternative text nor a decorative mark.
	d, _ = pdfuaDocument(t)
	must(t, d.AddRawImage(4, 4, 3, gradient(4, 4, 3), 50))
	_, err = d.Render()
	wantError(t, err, -4, "block 0 (image)")
	// Giving it a role lifts the refusal.
	must(t, d.AltLast("A grey gradient"))
	_, err = d.Render()
	must(t, err)

	// A heading level that skips: the first heading is 1.
	d, font = pdfuaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	must(t, d.HeadingLast(2))
	_, err = d.Render()
	wantError(t, err, -4, "block 0 (text)")

	// A missing title or language.
	d = newDoc(t)
	must(t, d.SetPdfUa(pdfgen.PdfUa2))
	f, ferr := d.AddFont(loadFont(t))
	must(t, ferr)
	must(t, d.AddTextWithFont("ABC", f, 12))
	_, err = d.Render()
	wantError(t, err, -4, "")
}

func TestPdfUaLevelsAndTurningItOff(t *testing.T) {
	d, font := pdfuaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	for _, bad := range []pdfgen.PdfUaLevel{1, -1, 3, 4, math.MaxInt32, math.MinInt32} {
		wantError(t, d.SetPdfUa(bad), -3, "PDF/UA level")
	}
	// The level stayed at PdfUa2 through the rejected calls.
	pdf, err := d.Render()
	must(t, err)
	contains(t, string(pdf), "/StructTreeRoot")
	must(t, d.SetPdfUa(pdfgen.PdfUaOff))
	pdf, err = d.Render()
	must(t, err)
	if bytes.Contains(pdf, []byte("/StructTreeRoot")) || bytes.Contains(pdf, []byte("pdfuaid")) {
		t.Error("PDF/UA is off but the file is still tagged")
	}
}

func TestPdfUaRolesAreRejectedImmediately(t *testing.T) {
	d, font := pdfuaDocument(t)
	// No block yet.
	wantError(t, d.HeadingLast(1), -3, "no block")
	wantError(t, d.AltLast("a"), -3, "no block")
	wantError(t, d.ArtifactLast(), -3, "no block")

	// Text: heading levels 1 to 6 only, no alternative text, one role.
	must(t, d.AddTextWithFont("ABC", font, 18))
	levels := []int{-1, 0, 7, 256, math.MaxInt32, math.MinInt32}
	if bits.UintSize == 64 {
		big := int64(1) << 40
		levels = append(levels, int(big), int(-big))
	}
	for _, bad := range levels {
		wantError(t, d.HeadingLast(bad), -3, "1 to 6")
	}
	wantError(t, d.AltLast("text takes no alt"), -3, "")
	must(t, d.HeadingLast(1))
	wantError(t, d.HeadingLast(2), -3, "already has a role")
	wantError(t, d.ArtifactLast(), -3, "already has a role")
	wantError(t, d.AltLast("a"), -3, "")

	// Image: no heading, alternative text rules, one role.
	must(t, d.AddRawImage(4, 4, 3, gradient(4, 4, 3), 50))
	wantError(t, d.HeadingLast(1), -3, "")
	for _, bad := range []string{"", "   ", "bell\a"} {
		wantError(t, d.AltLast(bad), -3, "alternative text")
	}
	wantError(t, d.AltLast(string(bytes.Repeat([]byte("a"), 1025))), -3, "alternative text")
	wantError(t, d.AltLast("a\xff"), -2, "")
	if err := d.AltLast("a\x00b"); err == nil {
		t.Error("NUL accepted")
	} else if _, ok := err.(*pdfgen.Error); ok {
		t.Errorf("NUL error is a *pdfgen.Error: %v", err)
	}
	must(t, d.AltLast("A grey gradient"))
	wantError(t, d.AltLast("again"), -3, "already has a role")
	wantError(t, d.ArtifactLast(), -3, "already has a role")

	// A page break is a block that takes no role.
	must(t, d.AddPageBreak())
	wantError(t, d.ArtifactLast(), -3, "")
	wantError(t, d.AltLast("a"), -3, "")
	wantError(t, d.HeadingLast(1), -3, "")

	// The rejected calls left the document renderable.
	_, err := d.Render()
	must(t, err)
}

func TestPdfUaRolesAreIgnoredWhenOff(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddText("Title", pdfgen.Helvetica, 18))
	must(t, d.HeadingLast(3)) // would skip levels if PDF/UA were on
	must(t, d.AddRawImage(4, 4, 3, gradient(4, 4, 3), 50))
	must(t, d.ArtifactLast())
	must(t, d.AddSvgString(svgSquare, 50))
	must(t, d.AltLast("A square"))
	pdf, err := d.Render()
	must(t, err)
	for _, not := range []string{"/StructTreeRoot", "/MarkInfo", "pdfuaid", "/Alt"} {
		if bytes.Contains(pdf, []byte(not)) {
			t.Errorf("unexpected %q", not)
		}
	}
	checkedTemp(t, pdf)
}

func TestPdfUaClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	for name, got := range map[string]error{
		"SetPdfUa":     d.SetPdfUa(pdfgen.PdfUa2),
		"HeadingLast":  d.HeadingLast(1),
		"AltLast":      d.AltLast("a"),
		"ArtifactLast": d.ArtifactLast(),
	} {
		if got != pdfgen.ErrClosed {
			t.Errorf("%s on a closed document = %v, want ErrClosed", name, got)
		}
	}
	var nilDoc *pdfgen.Document
	if got := nilDoc.SetPdfUa(pdfgen.PdfUa2); got != pdfgen.ErrClosed {
		t.Errorf("SetPdfUa on a nil document = %v, want ErrClosed", got)
	}
}
