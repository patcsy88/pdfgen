package pdfgen_test

import (
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

func TestLinksAndBookmarksRender(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddBookmark("Chapter One", 1))
	must(t, d.AddText("Visit the site", pdfgen.Helvetica, 12))
	must(t, d.LinkLastToURI("https://example.com/report"))
	must(t, d.AddPageBreak())
	must(t, d.AddAnchor("target"))
	must(t, d.AddBookmark("Section 1.1", 2))
	must(t, d.AddText("Anchor text", pdfgen.Helvetica, 12))
	must(t, d.AddText("Back to the anchor", pdfgen.Helvetica, 12))
	must(t, d.LinkLastToAnchor("target"))
	pdf, err := d.Render()
	must(t, err)
	out := qdf(t, checked(t, "links-bookmarks.pdf", pdf))
	contains(t, out, "/Subtype /Link")
	contains(t, out, "https://example.com/report")
	contains(t, out, "/Title (Chapter One)")
	contains(t, out, "/Title (Section 1.1)")
	contains(t, out, "/Outlines")
}

func TestLinksRejectedImmediately(t *testing.T) {
	d := newDoc(t)
	wantError(t, d.LinkLastToURI("https://example.com"), -3, "")
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	wantError(t, d.LinkLastToURI("javascript:alert(1)"), -3, "")
	must(t, d.LinkLastToURI("https://example.com"))
	wantError(t, d.LinkLastToURI("https://example.org"), -3, "")
	wantError(t, d.LinkLastToAnchor("a"), -3, "")
	wantError(t, d.AddBookmark("t", 0), -3, "")
	wantError(t, d.AddBookmark("t", 9), -3, "")
	wantError(t, d.AddBookmark("t", -1), -3, "")
	wantError(t, d.AddAnchor("a\xff"), -2, "")
	wantError(t, d.AddBookmark("a\xff", 1), -2, "")
	for _, err := range []error{d.AddAnchor("a\x00b"), d.AddBookmark("a\x00b", 1), d.LinkLastToURI("a\x00b")} {
		if err == nil {
			t.Fatal("NUL accepted")
		}
		if _, ok := err.(*pdfgen.Error); ok {
			t.Errorf("NUL error is a *pdfgen.Error: %v", err)
		}
	}
	// The rejected calls left the document renderable.
	_, err := d.Render()
	must(t, err)
}

func TestLinksRenderTimeErrors(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	must(t, d.LinkLastToAnchor("missing"))
	_, err := d.Render()
	wantError(t, err, -4, "")

	d = newDoc(t)
	must(t, d.AddBookmark("Deep", 2))
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	_, err = d.Render()
	wantError(t, err, -4, "")

	d = newDoc(t)
	must(t, d.AddBookmark(strings.Repeat("a", 1025), 1))
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	_, err = d.Render()
	wantError(t, err, -4, "")
}

func TestLinksUnusedIsUnchanged(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddText("plain", pdfgen.Helvetica, 12))
	must(t, d.AddPageBreak())
	must(t, d.AddText("text", pdfgen.Helvetica, 12))
	before, err := d.Render()
	must(t, err)
	wantError(t, d.LinkLastToURI("javascript:alert(1)"), -3, "")
	wantError(t, d.AddBookmark("t", 0), -3, "")
	wantError(t, d.AddBookmark("t", 9), -3, "")
	after, err := d.Render()
	must(t, err)
	if string(before) != string(after) {
		t.Error("rejected link/bookmark calls changed the rendered output")
	}
	out := qdf(t, checked(t, "links-unused.pdf", after))
	for _, s := range []string{"/Outlines", "/Annots", "/Subtype /Link"} {
		if strings.Contains(out, s) {
			t.Errorf("unexpected %s in output", s)
		}
	}
}

func TestLinksClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	for name, err := range map[string]error{
		"AddAnchor":        d.AddAnchor("a"),
		"AddBookmark":      d.AddBookmark("t", 1),
		"LinkLastToURI":    d.LinkLastToURI("https://example.com"),
		"LinkLastToAnchor": d.LinkLastToAnchor("a"),
	} {
		if err != pdfgen.ErrClosed {
			t.Errorf("%s after Close = %v, want ErrClosed", name, err)
		}
	}
}
