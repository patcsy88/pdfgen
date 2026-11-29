package pdfgen_test

import (
	"path/filepath"
	"strings"
	"testing"
	"time"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

// metaRender renders d with a line of text, writes it to test-output/ (qpdf --check must pass) and returns
// the raw PDF bytes as text. The XMP packet and the Info dictionary are stored uncompressed, so the checks
// below look at the raw bytes.
func metaRender(t *testing.T, d *pdfgen.Document, name string) string {
	t.Helper()
	must(t, d.AddText("Metadata test", pdfgen.Helvetica, 12))
	pdf, err := d.Render()
	must(t, err)
	checked(t, name, pdf)
	return string(pdf)
}

// notContains fails the test if text contains unwanted.
func notContains(t *testing.T, text, unwanted string) {
	t.Helper()
	if strings.Contains(text, unwanted) {
		t.Errorf("unexpected %q", unwanted)
	}
}

func TestMetadataSetAllFields(t *testing.T) {
	d := newDoc(t)
	fields := []struct {
		field pdfgen.MetadataField
		value string
		tag   string
	}{
		{pdfgen.MetadataTitle, "Quarterly report", "<dc:title>"},
		{pdfgen.MetadataAuthor, "Ada Lovelace", "<dc:creator>"},
		{pdfgen.MetadataSubject, "Figures for Q3", "<dc:description>"},
		{pdfgen.MetadataKeywords, "finance, report, q3", "<pdf:Keywords>"},
		{pdfgen.MetadataCreator, "report-tool 1.2", "<xmp:CreatorTool>"},
		{pdfgen.MetadataProducer, "pdfgen test", "<pdf:Producer>"},
		{pdfgen.MetadataLanguage, "en-GB", "<dc:language>"},
	}
	for _, f := range fields {
		must(t, d.SetMetadata(f.field, f.value))
	}
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-11-29T14:45:26+08:00"))
	must(t, d.SetMetadata(pdfgen.MetadataModified, "2026-11-29T06:45:27Z"))

	pdf := metaRender(t, d, "metadata-all-fields.pdf")
	contains(t, pdf, "<?xpacket begin=")
	contains(t, pdf, "<?xpacket end=")
	for _, f := range fields {
		contains(t, pdf, f.tag)
		contains(t, pdf, ">"+f.value+"<")
	}
	contains(t, pdf, "/Subtype /XML")
	contains(t, pdf, "/Lang (en-GB)")
	contains(t, pdf, "/CreationDate (D:20261129144526+08'00)")
	contains(t, pdf, "/ModDate (D:20261129064527Z)")
	contains(t, pdf, "<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>")
	contains(t, pdf, "<xmp:ModifyDate>2026-11-29T06:45:27Z</xmp:ModifyDate>")
	contains(t, pdf, "<xmp:MetadataDate>2026-11-29T06:45:27Z</xmp:MetadataDate>")
	contains(t, pdf, "/Info ")
	contains(t, pdf, "/Metadata ")
}

func TestMetadataDefaultWritesNothing(t *testing.T) {
	d := newDoc(t)
	pdf := metaRender(t, d, "metadata-default.pdf")
	for _, s := range []string{"<?xpacket", "/Metadata", "/Info", "/CreationDate", "/ModDate", "/Lang"} {
		notContains(t, pdf, s)
	}
}

func TestMetadataClearWithEmptyString(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Gone"))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, "de"))
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-01-02T03:04:05Z"))
	must(t, d.SetMetadata(pdfgen.MetadataModified, "2026-01-02T03:04:06Z"))

	// Clearing one field leaves the others.
	must(t, d.SetMetadata(pdfgen.MetadataTitle, ""))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, ""))
	must(t, d.SetMetadata(pdfgen.MetadataModified, ""))

	pdf := metaRender(t, d, "metadata-clear-partial.pdf")
	notContains(t, pdf, "Gone")
	notContains(t, pdf, "/Lang")
	notContains(t, pdf, "/ModDate")
	notContains(t, pdf, "<xmp:ModifyDate>")
	contains(t, pdf, "/CreationDate (D:20260102030405Z)")

	// Clearing the last field removes every metadata object.
	d = newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Gone"))
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-01-02T03:04:05Z"))
	must(t, d.SetMetadata(pdfgen.MetadataTitle, ""))
	must(t, d.SetMetadata(pdfgen.MetadataCreated, ""))
	pdf = metaRender(t, d, "metadata-clear-all.pdf")
	for _, s := range []string{"<?xpacket", "/Metadata", "/Info", "/CreationDate", "Gone"} {
		notContains(t, pdf, s)
	}
}

func TestMetadataClearDatesWithZeroTime(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Kept"))
	must(t, d.SetCreated(time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)))
	must(t, d.SetModified(time.Date(2026, 1, 2, 3, 4, 6, 0, time.UTC)))
	must(t, d.SetCreated(time.Time{}))
	must(t, d.SetModified(time.Time{}))
	pdf := metaRender(t, d, "metadata-clear-dates.pdf")
	contains(t, pdf, ">Kept<")
	for _, s := range []string{"/Info", "/CreationDate", "/ModDate", "<xmp:CreateDate>", "<xmp:ModifyDate>", "<xmp:MetadataDate>"} {
		notContains(t, pdf, s)
	}
}

func TestMetadataRejectedValuesKeepOldValue(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Keep me"))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, "en-GB"))
	must(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-11-29T14:45:26+08:00"))

	wantError(t, d.SetMetadata(pdfgen.MetadataTitle, "bad\x01title"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataTitle, strings.Repeat("a", 65537)), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataLanguage, "en_GB"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataCreated, "yesterday"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-11-29T14:45:26.5Z"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataCreated, "2026-02-30T00:00:00Z"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataModified, "2026-11-29 14:45:26Z"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataField(99), "x"), -3, "")
	wantError(t, d.SetMetadata(pdfgen.MetadataField(-1), "x"), -3, "")

	// A NUL is rejected in Go, before any native call.
	err := d.SetMetadata(pdfgen.MetadataTitle, "a\x00b")
	if err == nil {
		t.Error("NUL in a value was accepted")
	} else if _, ok := err.(*pdfgen.Error); ok {
		t.Errorf("NUL error is a *pdfgen.Error: %v", err)
	}

	pdf := metaRender(t, d, "metadata-rejected-keeps-old.pdf")
	contains(t, pdf, ">Keep me<")
	contains(t, pdf, "/Lang (en-GB)")
	contains(t, pdf, "/CreationDate (D:20261129144526+08'00)")
	notContains(t, pdf, "bad")
	notContains(t, pdf, "yesterday")
}

func TestMetadataTextLimit(t *testing.T) {
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataSubject, strings.Repeat("s", 65536)))
	pdf := metaRender(t, d, "metadata-64k.pdf")
	contains(t, pdf, ">"+strings.Repeat("s", 65536)+"<")
}

func TestMetadataTypedDates(t *testing.T) {
	plus8 := time.FixedZone("plus8", 8*3600)
	minus530 := time.FixedZone("minus530", -(5*3600 + 30*60))
	zeroZone := time.FixedZone("zero", 0)

	cases := []struct {
		name    string
		created time.Time
		modInfo string // wanted /CreationDate text
		xmp     string // wanted xmp:CreateDate text
	}{
		{"plus8", time.Date(2026, 11, 29, 14, 45, 26, 0, plus8), "D:20261129144526+08'00", "2026-11-29T14:45:26+08:00"},
		{"minus530", time.Date(2026, 11, 29, 1, 2, 3, 0, minus530), "D:20261129010203-05'30", "2026-11-29T01:02:03-05:30"},
		{"utc", time.Date(2026, 11, 29, 6, 45, 26, 0, time.UTC), "D:20261129064526Z", "2026-11-29T06:45:26Z"},
		{"zero-offset-zone", time.Date(2026, 11, 29, 6, 45, 26, 0, zeroZone), "D:20261129064526Z", "2026-11-29T06:45:26Z"},
		{"truncates-fraction", time.Date(2026, 11, 29, 14, 45, 26, 999999999, plus8), "D:20261129144526+08'00", "2026-11-29T14:45:26+08:00"},
		{"in-converted", time.Date(2026, 11, 29, 6, 45, 26, 0, time.UTC).In(plus8), "D:20261129144526+08'00", "2026-11-29T14:45:26+08:00"},
		{"year-1-not-midnight", time.Date(1, 1, 1, 0, 0, 1, 0, time.UTC), "D:00010101000001Z", "0001-01-01T00:00:01Z"},
		{"sub-minute-offset", time.Date(2026, 11, 29, 12, 0, 0, 0, time.FixedZone("x", 5*3600+30*60+15)), "D:20261129115945+05'30", "2026-11-29T11:59:45+05:30"},
		{"negative-sub-minute-offset", time.Date(2026, 11, 29, 12, 0, 0, 0, time.FixedZone("y", -(5*3600+30*60+15))), "D:20261129120015-05'30", "2026-11-29T12:00:15-05:30"},
		{"year-9999", time.Date(9999, 12, 31, 23, 59, 59, 0, time.UTC), "D:99991231235959Z", "9999-12-31T23:59:59Z"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			d := newDoc(t)
			must(t, d.SetCreated(c.created))
			must(t, d.SetModified(c.created))
			pdf := metaRender(t, d, "metadata-date-"+c.name+".pdf")
			contains(t, pdf, "/CreationDate ("+c.modInfo+")")
			contains(t, pdf, "/ModDate ("+c.modInfo+")")
			contains(t, pdf, "<xmp:CreateDate>"+c.xmp+"</xmp:CreateDate>")
			contains(t, pdf, "<xmp:ModifyDate>"+c.xmp+"</xmp:ModifyDate>")
		})
	}
}

func TestMetadataTypedDateOutOfRangeYear(t *testing.T) {
	d := newDoc(t)
	good := time.Date(2026, 11, 29, 6, 45, 26, 0, time.UTC)
	must(t, d.SetCreated(good))
	wantError(t, d.SetCreated(time.Date(10000, 1, 1, 0, 0, 0, 0, time.UTC)), -3, "")
	wantError(t, d.SetModified(time.Date(0, 1, 1, 0, 0, 0, 0, time.UTC)), -3, "")
	wantError(t, d.SetModified(time.Date(-5, 1, 1, 0, 0, 0, 0, time.UTC)), -3, "")
	pdf := metaRender(t, d, "metadata-date-bad-year.pdf")
	contains(t, pdf, "/CreationDate (D:20261129064526Z)")
	notContains(t, pdf, "/ModDate")
}

func TestMetadataEscapingAndUnicode(t *testing.T) {
	d := newDoc(t)
	title := `Tom & Jerry <"quoted"> 'single'`
	author := "日本語の著者 ✓ Zoë 😀"
	must(t, d.SetMetadata(pdfgen.MetadataTitle, title))
	must(t, d.SetMetadata(pdfgen.MetadataAuthor, author))
	must(t, d.SetMetadata(pdfgen.MetadataKeywords, "a&b, c<d"))
	must(t, d.SetMetadata(pdfgen.MetadataSubject, "line one\nline\ttwo"))
	pdf := metaRender(t, d, "metadata-escaping.pdf")
	contains(t, pdf, "Tom &amp; Jerry &lt;")
	notContains(t, pdf, "Tom & Jerry")
	notContains(t, pdf, "<\"quoted\">")
	contains(t, pdf, author)
	contains(t, pdf, "a&amp;b, c&lt;d")
	contains(t, pdf, "line one\nline\ttwo")
}

func TestMetadataNonLatinTitleWithQpdfJSON(t *testing.T) {
	// The catalog has a /Metadata stream that qpdf can find and the file is still well formed.
	d := newDoc(t)
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Überblick – 概要"))
	must(t, d.SetMetadata(pdfgen.MetadataLanguage, "ja"))
	pdf := metaRender(t, d, "metadata-qpdf-json.pdf")
	contains(t, pdf, "Überblick – 概要")
	path := filepath.Join(outDir, "metadata-qpdf-json.pdf")
	status, out := qpdf(t, "--json", "--json-key=qpdf", path)
	if status != 0 {
		t.Fatalf("qpdf --json: %s", out)
	}
	contains(t, out, "/Metadata")
	contains(t, out, "/Lang")
}

func TestMetadataClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	if err := d.SetMetadata(pdfgen.MetadataTitle, "x"); err != pdfgen.ErrClosed {
		t.Errorf("SetMetadata after Close = %v, want ErrClosed", err)
	}
	if err := d.SetCreated(time.Now()); err != pdfgen.ErrClosed {
		t.Errorf("SetCreated after Close = %v, want ErrClosed", err)
	}
	if err := d.SetModified(time.Time{}); err != pdfgen.ErrClosed {
		t.Errorf("SetModified after Close = %v, want ErrClosed", err)
	}
}
