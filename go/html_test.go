package pdfgen_test

import (
	"bytes"
	"errors"
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

const htmlPage = "<h1>Report</h1>\n<p>Hello world</p>\n<p><a href=\"https://example.com/x\">Read more</a></p>"

func TestHtmlPageRendersAndItsTextAndLinkReadBack(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	must(t, d.AddHtml(htmlPage, false))
	pdf, err := d.Render()
	must(t, err)
	path := checked(t, "html.pdf", pdf)
	if n := pageCount(t, path); n != 1 {
		t.Errorf("pages = %d, want 1", n)
	}
	text := qdf(t, path)
	for _, want := range []string{"(Report) Tj", "(Hello world) Tj", "(Read more) Tj", "/URI (https://example.com/x)"} {
		contains(t, text, want)
	}
	if strings.Contains(text, "/Outlines") {
		t.Error("no bookmarks were asked for")
	}

	// A second page appends after the first.
	must(t, d.AddHtml("<p>Second</p>", false))
	pdf, err = d.Render()
	must(t, err)
	both := qdf(t, checked(t, "html_two.pdf", pdf))
	if strings.Index(both, "(Report) Tj") > strings.Index(both, "(Second) Tj") {
		t.Error("the second page came first")
	}
}

func TestHtmlBookmarksFlagAddsAnOutlineForTheHeadings(t *testing.T) {
	marked := render(t, func(d *pdfgen.Document) { must(t, d.AddHtml(htmlPage, true)) })
	text := qdf(t, checked(t, "html_bookmarks.pdf", marked))
	contains(t, text, "/Outlines")
	contains(t, text, "/Title (Report)")
	plain := render(t, func(d *pdfgen.Document) { must(t, d.AddHtml(htmlPage, false)) })
	if bytes.Equal(plain, marked) {
		t.Error("bookmarks changed nothing")
	}
}

func TestHtmlErrorCarriesTheLineAndTheFeatureAndChangesNothing(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	must(t, d.AddText("Existing", pdfgen.Helvetica, 12))
	must(t, d.AddHtml("<p>kept</p>", false))
	before, err := d.Render()
	must(t, err)

	for _, c := range []struct{ page, line, what string }{
		{"<html lang=\"fr\"><head><title>New</title></head><body>\n<h1>T</h1>\n<p style=\"float: left\">x</p></body></html>", "line 3", "float"},
		{"<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>", "line 3", "script"},
		{"<h1>T</h1>\n<p>x <b>y</b> z</p>", "line 2", "split"},
		{"<p>ok</p>\n<p>unclosed", "line 2", "p"},
	} {
		err := d.AddHtml(c.page, true)
		wantError(t, err, -4, "bad html")
		wantError(t, err, -4, c.line)
		wantError(t, err, -4, c.what)
		after, rerr := d.Render()
		must(t, rerr)
		if !bytes.Equal(after, before) {
			t.Errorf("%q changed the document", c.page)
		}
	}

	wantError(t, d.AddHtml("<p>\xff</p>", false), -2, "")
	wantError(t, d.AddHtml(strings.Repeat(" ", 16<<20+1), false), -4, "limit")
	after, err := d.Render()
	must(t, err)
	if !bytes.Equal(after, before) {
		t.Error("a rejected page changed the document")
	}
}

func TestHtmlOnAClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	if err := d.AddHtml(htmlPage, false); !errors.Is(err, pdfgen.ErrClosed) {
		t.Errorf("AddHtml err = %v, want ErrClosed", err)
	}
}

func TestNameFontLetsFontFamilyUseAnAddedFontAndRefusesADuplicate(t *testing.T) {
	ttf := loadFont(t)
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	regular, err := d.AddFont(ttf)
	must(t, err)
	bold, err := d.AddFont(ttf)
	must(t, err)
	must(t, d.NameFont("Test", regular))
	for _, name := range []string{"test", "a,b", ""} {
		wantError(t, d.NameFont(name, bold), -3, "bad font")
	}
	must(t, d.NameFont("Test Bold", bold))

	must(t, d.AddHtml("<p style=\"font-family: Test\">ABC</p>\n<p style=\"font-family: Test Bold\">ABC</p>", false))
	pdf, err := d.Render()
	must(t, err)
	contains(t, checkedTemp(t, pdf), "/Type0")

	err = d.AddHtml("<p>ok</p>\n<p style=\"font-family: Nowhere\">x</p>", false)
	wantError(t, err, -4, "line 2")
	wantError(t, err, -4, "Nowhere")
	after, err := d.Render()
	must(t, err)
	if !bytes.Equal(after, pdf) {
		t.Error("a rejected page changed the document")
	}
}

func TestNameFontChecksItsArguments(t *testing.T) {
	one, err := pdfgen.NewDocument()
	must(t, err)
	two, err := pdfgen.NewDocument()
	must(t, err)
	defer two.Close()
	font, err := one.AddFont(loadFont(t))
	must(t, err)

	if err := two.NameFont("Test", font); err == nil || !strings.Contains(err.Error(), "different document") {
		t.Errorf("a font from another document: err = %v", err)
	}
	if err := one.NameFont("Test", nil); err == nil {
		t.Error("a nil font was accepted")
	}
	if err := one.NameFont("Te\x00st", font); err == nil || !strings.Contains(err.Error(), "NUL") {
		t.Errorf("a NUL in the name: err = %v", err)
	}
	one.Close()
	if err := one.NameFont("Test", font); !errors.Is(err, pdfgen.ErrClosed) {
		t.Errorf("NameFont on a closed document: err = %v, want ErrClosed", err)
	}
}
