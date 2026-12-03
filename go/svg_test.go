package pdfgen_test

import (
	"bytes"
	"math"
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

const svgDoc = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">` +
	`<rect x="10" y="5" width="30" height="20" fill="#f00" fill-opacity="0.5"/>` +
	`<path d="M0 0 L100 50" stroke="blue"/><text x="5" y="45" font-size="8">Hi</text></svg>`

func TestSvgIsDrawnAsVectorOperatorsNotAnImage(t *testing.T) {
	pdf := render(t, func(d *pdfgen.Document) { must(t, d.AddSvgString(svgDoc, 200)) })
	path := checked(t, "svg.pdf", pdf)
	text := qdf(t, path)
	// A 100 x 50 viewBox at 200 pt is 200 x 100 pt, clipped at the top margin (y 792 - 100).
	for _, want := range []string{
		"50 692 200 100 re W n", "2 0 0 -2 50 792 cm", "1 0 0 rg", "0 0 1 RG",
		"0 0 m\n100 50 l\nB", // an open path is filled (black by default) as well as stroked
		"(Hi) Tj", "/Type /ExtGState",
	} {
		contains(t, text, want)
	}
	if strings.Contains(text, "/Subtype /Image") {
		t.Error("an svg is not an image")
	}
	if n := pageCount(t, path); n != 1 {
		t.Errorf("pages = %d, want 1", n)
	}
}

func TestSvgStringAndBytesGiveTheSameDocument(t *testing.T) {
	a := render(t, func(d *pdfgen.Document) { must(t, d.AddSvgString(svgDoc, 120)) })
	b := render(t, func(d *pdfgen.Document) { must(t, d.AddSvg([]byte(svgDoc), 120)) })
	if !bytes.Equal(a, b) {
		t.Error("string and bytes differ")
	}
	if !bytes.Equal(a, render(t, func(d *pdfgen.Document) { must(t, d.AddSvgString(svgDoc, 120)) })) {
		t.Error("not deterministic")
	}
	checked(t, "svg_alike.pdf", a)
}

func TestSvgTextIsUtf8(t *testing.T) {
	svg := "<svg viewBox=\"0 0 100 20\"><text x=\"1\" y=\"15\" font-size=\"10\">caf\u00e9 \u4e2d</text></svg>"
	text := qdf(t, checked(t, "svg_utf8.pdf", render(t, func(d *pdfgen.Document) { must(t, d.AddSvgString(svg, 100)) })))
	// The helper returns the file's bytes: the WinAnsi byte E9 for e-acute, and `?` for the character outside WinAnsi.
	if !strings.Contains(text, "(caf\xe9 ?) Tj") {
		t.Error("WinAnsi text missing from the content stream")
	}
}

func TestRejectedSvgCarriesTheLineAndFeatureAndChangesNothing(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	must(t, d.AddText("kept", pdfgen.Helvetica, 12))
	before, err := d.Render()
	must(t, err)

	err = d.AddSvgString("<svg viewBox=\"0 0 10 10\">\n<linearGradient id=\"g\"/></svg>", 100)
	wantError(t, err, -4, "line 2")
	wantError(t, err, -4, "linearGradient")
	wantError(t, d.AddSvgString(`<svg viewBox="0 0 10 10"><rect width="1" height="1" fill="url(#g)"/></svg>`, 100), -4, "paint server")
	wantError(t, d.AddSvgString(`<!DOCTYPE svg [<!ENTITY x "y">]><svg viewBox="0 0 1 1"/>`, 100), -4, "DOCTYPE")
	wantError(t, d.AddSvg([]byte{0x3c, 0x73, 0xff}, 100), -4, "UTF-8")
	wantError(t, d.AddSvg(nil, 100), -4, "no root")
	wantError(t, d.AddSvg(make([]byte, 8<<20+1), 100), -4, "bytes")

	after, err := d.Render()
	must(t, err)
	if !bytes.Equal(before, after) {
		t.Error("a rejected SVG changed the document")
	}
}

func TestSvgWidthMustBePositiveAndFinite(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	defer d.Close()
	for _, w := range []float32{0, -1, float32(math.NaN()), float32(math.Inf(1))} {
		wantError(t, d.AddSvgString(svgDoc, w), -3, "svg width")
	}
}

func TestSvgBlocksCanBeLinkedAndNamedAndFlowLikeImages(t *testing.T) {
	pdf := render(t, func(d *pdfgen.Document) {
		must(t, d.AddBookmark("Figure", 1))
		must(t, d.AddAnchor("fig"))
		must(t, d.AddSvgString(svgDoc, 100))
		must(t, d.LinkLastToURI("https://example.com/f"))
		must(t, d.AddText("see the figure", pdfgen.Helvetica, 12))
		must(t, d.LinkLastToAnchor("fig"))
	})
	text := qdf(t, checked(t, "svg_links.pdf", pdf))
	if n := strings.Count(text, "/Subtype /Link"); n != 2 {
		t.Errorf("links = %d, want 2", n)
	}
	contains(t, text, "/URI (https://example.com/f)")
	contains(t, text, "/Outlines")

	// 300 pt high and 8 pt apart: two to a page.
	flow := render(t, func(d *pdfgen.Document) {
		for range 5 {
			must(t, d.AddSvgString(`<svg viewBox="0 0 400 300"/>`, 400))
		}
	})
	if n := pageCount(t, checked(t, "svg_flow.pdf", flow)); n != 3 {
		t.Errorf("pages = %d, want 3", n)
	}
}

func TestSvgOnAClosedDocumentReturnsErrClosed(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	if err := d.AddSvgString(svgDoc, 100); err != pdfgen.ErrClosed {
		t.Errorf("AddSvgString after Close = %v, want ErrClosed", err)
	}
	if err := d.AddSvg([]byte(svgDoc), 100); err != pdfgen.ErrClosed {
		t.Errorf("AddSvg after Close = %v, want ErrClosed", err)
	}
}
