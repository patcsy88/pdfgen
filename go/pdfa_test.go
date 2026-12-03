package pdfgen_test

// PDF/A-4. The files go to go/pdfa-output/, which CI validates with veraPDF. They stay out of test-output/: the
// Arlington check run over it has no model for an output intent or a CID font.

import (
	"bytes"
	"os"
	"path/filepath"
	"sync"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

var pdfaOnce sync.Once

// pdfaChecked writes the PDF to pdfa-output/ and requires `qpdf --check` to exit 0.
func pdfaChecked(t *testing.T, name string, pdf []byte) {
	t.Helper()
	dir := "pdfa-output"
	pdfaOnce.Do(func() {
		must(t, os.RemoveAll(dir))
		must(t, os.MkdirAll(dir, 0o755))
	})
	path := filepath.Join(dir, name)
	must(t, os.WriteFile(path, pdf, 0o644))
	if status, out := qpdf(t, "--check", path); status != 0 {
		t.Fatalf("qpdf --check exited %d for %s:\n%s", status, name, out)
	}
}

// pdfaDocument is a PDF/A-4 document with language, title, created date and the fixture font.
func pdfaDocument(t *testing.T) (*pdfgen.Document, *pdfgen.CustomFont) {
	t.Helper()
	d, err := pdfgen.NewDocument()
	must(t, err)
	t.Cleanup(d.Close)
	must(t, d.SetPdfa(pdfgen.PdfaA4))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, "en-GB"))
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "PDF/A from Go"))
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-11-29T14:45:26+08:00"))
	f, err := d.AddFont(loadFont(t))
	must(t, err)
	return d, f
}

func TestPdfaFileHasXmpOutputIntentAndNoBuiltInFonts(t *testing.T) {
	d, font := pdfaDocument(t)
	must(t, d.AddTextWithFont("ABC DEA BCD", font, 14))
	tbl, err := pdfgen.NewTable([]float32{100, 100}, 10)
	must(t, err)
	defer tbl.Close()
	must(t, tbl.SetHeader("AB", "CD"))
	must(t, tbl.AddRow("A", "B"))
	must(t, d.AddTableWithFont(tbl, font))
	must(t, d.AddSvgString(`<svg viewBox="0 0 10 10"><rect width="5" height="5" fill-opacity="0.5"/></svg>`, 50))
	must(t, d.SetPageText(pdfgen.PageSlotFooterCenter, "ABC"))
	must(t, d.SetPageBandStyleWithFont(pdfgen.BandFooter, font, 9))
	pdf, err := d.Render()
	must(t, err)
	again, err := d.Render()
	must(t, err)
	if !bytes.Equal(pdf, again) {
		t.Error("two renders differ")
	}
	text := string(pdf)
	for _, want := range []string{"<pdfaid:part>4</pdfaid:part>", "<pdfaid:rev>2020</pdfaid:rev>", "/OutputIntents", "/Lang (en-GB)"} {
		contains(t, text, want)
	}
	for _, not := range []string{"/BaseFont /Helvetica", "/CreationDate"} {
		if bytes.Contains(pdf, []byte(not)) {
			t.Errorf("unexpected %q", not)
		}
	}
	pdfaChecked(t, "go_pdfa.pdf", pdf)
}

func TestPdfaRefusesABuiltInFaceAndNamesTheBlock(t *testing.T) {
	d, font := pdfaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	must(t, d.AddText("built-in", pdfgen.Courier, 12))
	_, err := d.Render()
	wantError(t, err, -4, "block 1 (text)")

	d, _ = pdfaDocument(t)
	tbl, terr := pdfgen.NewTable([]float32{100}, 10)
	must(t, terr)
	defer tbl.Close()
	must(t, tbl.AddRow("A"))
	must(t, d.AddTable(tbl))
	_, err = d.Render()
	wantError(t, err, -4, "block 0 (table)")

	// A character the font lacks is refused too: PDF/A forbids .notdef.
	d, font = pdfaDocument(t)
	must(t, d.AddTextWithFont("ABC z", font, 12))
	_, err = d.Render()
	wantError(t, err, -4, "block 0 (text)")
	wantError(t, err, -4, "U+007A")
}

func TestPdfaLevelsAndTurningItOff(t *testing.T) {
	d, font := pdfaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	for _, bad := range []pdfgen.PdfaLevel{2, -1, 3, 5} {
		wantError(t, d.SetPdfa(bad), -3, "PDF/A level")
	}
	pdf, err := d.Render()
	must(t, err)
	contains(t, string(pdf), "pdfaid")
	must(t, d.SetPdfa(pdfgen.PdfaOff))
	pdf, err = d.Render()
	must(t, err)
	if bytes.Contains(pdf, []byte("pdfaid")) || bytes.Contains(pdf, []byte("/OutputIntents")) {
		t.Error("PDF/A is off but the file still carries it")
	}
}

func TestAddTableWithFontChecksItsArguments(t *testing.T) {
	one, err := pdfgen.NewDocument()
	must(t, err)
	defer one.Close()
	two, err := pdfgen.NewDocument()
	must(t, err)
	defer two.Close()
	font, err := one.AddFont(loadFont(t))
	must(t, err)
	tbl, err := pdfgen.NewTable([]float32{100}, 10)
	must(t, err)
	defer tbl.Close()
	must(t, tbl.SetHeader("AB"))
	must(t, tbl.AddRow("A"))
	if err := one.AddTableWithFont(tbl, nil); err == nil {
		t.Error("a nil font must be rejected")
	}
	if err := two.AddTableWithFont(tbl, font); err == nil {
		t.Error("a font of another document must be rejected")
	}
	must(t, one.AddTableWithFont(tbl, font))
	pdf, err := one.Render()
	must(t, err)
	contains(t, checkedTemp(t, pdf), "/Type0")
}
