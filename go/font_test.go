package pdfgen_test

import (
	"errors"
	"os"
	"path/filepath"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

// loadFont reads the synthetic TrueType fixture; the tests run in go/.
func loadFont(t *testing.T) []byte {
	t.Helper()
	ttf, err := os.ReadFile(filepath.Join("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf"))
	if err != nil {
		t.Fatalf("font fixture: %v", err)
	}
	return ttf
}

// checkedTemp qpdf-checks pdf in the OS temp dir and returns its decompressed text. Custom-font PDFs stay out
// of test-output/ because the Arlington check cannot validate Type0 fonts yet.
func checkedTemp(t *testing.T, pdf []byte) string {
	t.Helper()
	f, err := os.CreateTemp("", "pdfgen-font-*.pdf")
	if err != nil {
		t.Fatal(err)
	}
	path := f.Name()
	defer os.Remove(path)
	_, werr := f.Write(pdf)
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		t.Fatal(werr)
	}
	if status, out := qpdf(t, "--check", path); status != 0 {
		t.Fatalf("qpdf --check exited %d:\n%s", status, out)
	}
	return qdf(t, path)
}

func TestCustomFontRendersType0(t *testing.T) {
	ttf := loadFont(t)
	pdf := render(t, func(d *pdfgen.Document) {
		f, err := d.AddFont(ttf)
		must(t, err)
		must(t, d.AddTextWithFont("AB W i \u0416\u4e2d\U0001F600", f, 14))
	})
	contains(t, checkedTemp(t, pdf), "/Type0")
}

func TestTwoCustomFontsAndBuiltinTogether(t *testing.T) {
	ttf := loadFont(t)
	pdf := render(t, func(d *pdfgen.Document) {
		a, err := d.AddFont(ttf)
		must(t, err)
		b, err := d.AddFont(ttf)
		must(t, err)
		if a == b {
			t.Fatal("two AddFont calls returned the same handle")
		}
		must(t, d.AddTextWithFont("ABC", a, 12))
		must(t, d.AddText("built-in", pdfgen.Courier, 12))
		must(t, d.AddTextWithFont("DEW", b, 12))
	})
	contains(t, checkedTemp(t, pdf), "/Type0")
}

func TestCustomFontFromOtherDocumentRejected(t *testing.T) {
	ttf := loadFont(t)
	d1, err := pdfgen.NewDocument()
	must(t, err)
	defer d1.Close()
	d2, err := pdfgen.NewDocument()
	must(t, err)
	defer d2.Close()
	f1, err := d1.AddFont(ttf)
	must(t, err)
	err = d2.AddTextWithFont("A", f1, 12)
	var pe *pdfgen.Error
	if err == nil || errors.As(err, &pe) {
		t.Fatalf("want a wrapper argument error, got %v", err)
	}
	// The handle still works with its own document while another one exists.
	must(t, d1.AddTextWithFont("A", f1, 12))
	if err := d1.AddTextWithFont("A", nil, 12); err == nil {
		t.Error("nil font accepted")
	}
}

func TestAddFontBadBytes(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	_, err = d.AddFont([]byte{1, 2, 3, 4, 5, 6, 7, 8})
	wantError(t, err, -4, "bad font")
	_, err = d.AddFont(nil)
	wantError(t, err, -4, "bad font")
	_, err = d.AddFont([]byte{})
	wantError(t, err, -4, "bad font")
}

func TestCustomFontAfterClose(t *testing.T) {
	ttf := loadFont(t)
	d, err := pdfgen.NewDocument()
	must(t, err)
	f, err := d.AddFont(ttf)
	must(t, err)
	d.Close()
	if err := d.AddTextWithFont("A", f, 12); err != pdfgen.ErrClosed {
		t.Errorf("AddTextWithFont after Close = %v, want ErrClosed", err)
	}
	if _, err := d.AddFont(ttf); err != pdfgen.ErrClosed {
		t.Errorf("AddFont after Close = %v, want ErrClosed", err)
	}
}

func TestCustomFontWorksThroughACopyOfTheDocument(t *testing.T) {
	ttf := loadFont(t)
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	f, err := d.AddFont(ttf)
	must(t, err)
	c := *d // copies share the native handle
	must(t, c.AddTextWithFont("A", f, 12))
	g, err := c.AddFont(ttf)
	must(t, err)
	must(t, d.AddTextWithFont("A", g, 12))
}
