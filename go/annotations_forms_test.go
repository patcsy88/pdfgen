package pdfgen_test

import (
	"math"
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

func TestAnnotatedBlocksAndAFormRender(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddText("A marked paragraph.", pdfgen.Helvetica, 12))
	must(t, d.LinkLastToURI("https://example.com/a"))
	for _, k := range []pdfgen.AnnotKind{pdfgen.AnnotHighlight, pdfgen.AnnotUnderline, pdfgen.AnnotStrikeOut, pdfgen.AnnotNote} {
		must(t, d.AnnotateLast(k, "comment"))
	}
	must(t, d.AddRawImage(2, 2, 3, gradient(2, 2, 3), 40))
	must(t, d.AnnotateLast(pdfgen.AnnotNote, "an image note"))
	must(t, d.AddTextField("full_name", "Ann", 200, 20, pdfgen.FieldOptions{Required: true, Tooltip: "Your name"}))
	must(t, d.AddTextField("notes", "a\nb", 300, 60, pdfgen.FieldOptions{Multiline: true, ReadOnly: true}))
	must(t, d.AddCheckbox("agree", true, 14, pdfgen.FieldOptions{}))
	must(t, d.AddRadio("size", "small", false, 14, pdfgen.FieldOptions{}))
	must(t, d.AddRadio("size", "large", true, 14, pdfgen.FieldOptions{}))
	must(t, d.AddDropdown("colour", []string{"red", "green", "blue"}, 1, 150, 20, pdfgen.FieldOptions{}))
	pdf, err := d.Render()
	must(t, err)
	out := qdf(t, checked(t, "annotations-form.pdf", pdf))
	for _, s := range []string{"/Subtype /Highlight", "/Subtype /Underline", "/Subtype /StrikeOut", "/Subtype /Text",
		"/AcroForm", "/TU (Your name)", "/V /large"} {
		contains(t, out, s)
	}
	for _, name := range []string{"full_name", "notes", "agree", "size", "colour"} {
		contains(t, out, "/T ("+name+")")
	}
	if n := strings.Count(out, "/Subtype /Widget"); n != 6 {
		t.Errorf("%d widgets, want 6", n)
	}
}

func TestAnnotationsRejectedImmediately(t *testing.T) {
	d := newDoc(t)
	wantError(t, d.AnnotateLast(pdfgen.AnnotNote, "n"), -3, "bad annotation") // no block
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	before, err := d.Render()
	must(t, err)
	wantError(t, d.AnnotateLast(pdfgen.AnnotKind(4), "x"), -3, "")
	wantError(t, d.AnnotateLast(pdfgen.AnnotKind(-1), "x"), -3, "")
	wantError(t, d.AnnotateLast(pdfgen.AnnotHighlight, ""), -3, "")
	wantError(t, d.AnnotateLast(pdfgen.AnnotHighlight, strings.Repeat("x", 4097)), -3, "")
	wantError(t, d.AnnotateLast(pdfgen.AnnotHighlight, "a\xff"), -2, "")
	if after, err := d.Render(); err != nil || string(after) != string(before) {
		t.Errorf("rejected annotations changed the document (err %v)", err)
	}
	must(t, d.AnnotateLast(pdfgen.AnnotHighlight, "once"))
	wantError(t, d.AnnotateLast(pdfgen.AnnotHighlight, "twice"), -3, "bad annotation")
	must(t, d.AddRawImage(2, 2, 3, gradient(2, 2, 3), 40))
	wantError(t, d.AnnotateLast(pdfgen.AnnotUnderline, "x"), -3, "bad annotation")
	err = d.AnnotateLast(pdfgen.AnnotNote, "a\x00b")
	if err == nil {
		t.Fatal("NUL accepted")
	}
	if _, ok := err.(*pdfgen.Error); ok {
		t.Errorf("NUL error is a *pdfgen.Error: %v", err)
	}
}

func TestFieldArgumentsRejectedImmediately(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddText("x", pdfgen.Helvetica, 12))
	before, err := d.Render()
	must(t, err)
	none := pdfgen.FieldOptions{}
	for _, bad := range []float32{0, -1, float32(math.NaN()), float32(math.Inf(1))} {
		wantError(t, d.AddTextField("t", "", bad, 20, none), -3, "")
		wantError(t, d.AddTextField("t", "", 100, bad, none), -3, "")
		wantError(t, d.AddCheckbox("c", false, bad, none), -3, "")
		wantError(t, d.AddRadio("g", "a", false, bad, none), -3, "")
		wantError(t, d.AddDropdown("d", []string{"a"}, -1, bad, 20, none), -3, "")
	}
	multiline := pdfgen.FieldOptions{Multiline: true}
	wantError(t, d.AddCheckbox("c", false, 14, multiline), -3, "")
	wantError(t, d.AddRadio("g", "a", false, 14, multiline), -3, "")
	wantError(t, d.AddDropdown("d", []string{"a"}, -1, 200, 20, multiline), -3, "")
	for _, sel := range []int{-2, math.MinInt32, math.MaxInt32 + 1} {
		wantError(t, d.AddDropdown("d", []string{"a"}, sel, 200, 20, none), -3, "")
	}
	wantError(t, d.AddTextField("a\xff", "", 100, 20, none), -2, "")
	wantError(t, d.AddTextField("t", "\xff", 100, 20, none), -2, "")
	wantError(t, d.AddTextField("t", "", 100, 20, pdfgen.FieldOptions{Tooltip: "\xff"}), -2, "")
	wantError(t, d.AddDropdown("d", []string{"a\xff"}, -1, 200, 20, none), -2, "")
	for name, err := range map[string]error{
		"name":    d.AddTextField("a\x00b", "", 100, 20, none),
		"value":   d.AddTextField("t", "v\x00", 100, 20, none),
		"tooltip": d.AddTextField("t", "", 100, 20, pdfgen.FieldOptions{Tooltip: "a\x00"}),
		"check":   d.AddCheckbox("a\x00", false, 14, none),
		"export":  d.AddRadio("g", "a\x00", false, 14, none),
		"choice":  d.AddDropdown("d", []string{"a\x00"}, -1, 200, 20, none),
	} {
		if err == nil {
			t.Errorf("%s: NUL accepted", name)
		} else if _, ok := err.(*pdfgen.Error); ok {
			t.Errorf("%s: NUL error is a *pdfgen.Error: %v", name, err)
		}
	}
	after, err := d.Render()
	must(t, err)
	if string(before) != string(after) {
		t.Error("rejected field calls changed the rendered output")
	}
	if strings.Contains(string(after), "/AcroForm") {
		t.Error("unexpected /AcroForm")
	}
}

func TestFieldRulesCheckedByRender(t *testing.T) {
	none := pdfgen.FieldOptions{}
	fails := func(build func(d *pdfgen.Document)) string {
		t.Helper()
		d := newDoc(t)
		build(d)
		_, err := d.Render()
		wantError(t, err, -4, "bad field")
		pe, _ := err.(*pdfgen.Error)
		if pe == nil {
			return ""
		}
		return pe.Message
	}
	msg := fails(func(d *pdfgen.Document) {
		must(t, d.AddTextField("a", "", 100, 20, none))
		must(t, d.AddCheckbox("a", false, 14, none))
	})
	for _, s := range []string{"block 1", `"a"`} {
		contains(t, msg, s)
	}
	contains(t, fails(func(d *pdfgen.Document) { must(t, d.AddTextField("a.b", "", 100, 20, none)) }), "a.b")
	contains(t, fails(func(d *pdfgen.Document) { must(t, d.AddTextField("t", "a\nb", 100, 20, none)) }), "single-line")
	contains(t, fails(func(d *pdfgen.Document) { must(t, d.AddDropdown("d", []string{"a"}, 1, 200, 20, none)) }), "out of range")
	contains(t, fails(func(d *pdfgen.Document) { must(t, d.AddDropdown("d", nil, -1, 200, 20, none)) }), "options")
	contains(t, fails(func(d *pdfgen.Document) { must(t, d.AddTextField("t", "", 500, 20, none)) }), "495")
	contains(t, fails(func(d *pdfgen.Document) {
		must(t, d.AddRadio("g", "a", true, 14, none))
		must(t, d.AddRadio("g", "b", true, 14, none))
	}), "selected")
	contains(t, fails(func(d *pdfgen.Document) {
		must(t, d.AddRadio("g", "a", false, 14, none))
		must(t, d.AddRadio("g", "a", false, 14, none))
	}), "twice")
}

func TestPdfARefusesFields(t *testing.T) {
	d := newDoc(t)
	must(t, d.AddCheckbox("c", false, 14, pdfgen.FieldOptions{Tooltip: "box"}))
	must(t, d.SetPdfa(pdfgen.PdfaA4))
	_, err := d.Render()
	wantError(t, err, -4, "Helvetica")
}

func TestAnnotationsAndFieldsClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	none := pdfgen.FieldOptions{}
	for name, err := range map[string]error{
		"AnnotateLast": d.AnnotateLast(pdfgen.AnnotNote, "n"),
		"AddTextField": d.AddTextField("t", "", 100, 20, none),
		"AddCheckbox":  d.AddCheckbox("c", false, 14, none),
		"AddRadio":     d.AddRadio("g", "a", false, 14, none),
		"AddDropdown":  d.AddDropdown("d", []string{"a"}, -1, 200, 20, none),
	} {
		if err != pdfgen.ErrClosed {
			t.Errorf("%s after Close = %v, want ErrClosed", name, err)
		}
	}
}
