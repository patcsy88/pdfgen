package pdfgen_test

// AES-256 encryption. qpdf is the oracle: it opens the files with the passwords, reports revision 6, AESv3 and
// the permission bits, and decrypts them. Encrypted files go to a temp directory, not to test-output/: the
// Arlington check run over that directory cannot open them.

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

// encFile writes pdf to a .pdf file in the test's temp directory and returns its path.
func encFile(t *testing.T, pdf []byte) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "enc.pdf")
	must(t, os.WriteFile(path, pdf, 0o644))
	return path
}

// qpdfOpens reports whether `qpdf --check` accepts the file with the password; "" gives none.
func qpdfOpens(t *testing.T, path, password string) bool {
	t.Helper()
	args := []string{"--check"}
	if password != "" {
		args = append(args, "--password="+password)
	}
	status, _ := qpdf(t, append(args, path)...)
	return status == 0
}

// qpdfEncryption returns the report of `qpdf --show-encryption` for a password that opens the file, and its
// permission lines as qpdf words them. qpdf exits 0 for a wrong password, so that case is checked here.
func qpdfEncryption(t *testing.T, path, password string) (string, map[string]bool) {
	t.Helper()
	status, out := qpdf(t, "--show-encryption", "--password="+password, path)
	if status != 0 || strings.Contains(out, "Incorrect password") {
		t.Fatalf("qpdf --show-encryption with password %q: exit %d\n%s", password, status, out)
	}
	perms := map[string]bool{}
	for _, line := range strings.Split(out, "\n") {
		if k, v, ok := strings.Cut(strings.TrimSpace(line), ": "); ok && (v == "allowed" || v == "not allowed") {
			perms[k] = v == "allowed"
		}
	}
	return out, perms
}

// qpdfWording is how `qpdf --show-encryption` names each permission.
var qpdfWording = []struct {
	perm pdfgen.Permission
	line string
}{
	{pdfgen.PermPrint, "print low resolution"},
	{pdfgen.PermModify, "modify other"},
	{pdfgen.PermCopy, "extract for any purpose"},
	{pdfgen.PermAnnotate, "modify annotations"},
	{pdfgen.PermFillForms, "modify forms"},
	{pdfgen.PermAccessibility, "extract for accessibility"},
	{pdfgen.PermAssemble, "modify document assembly"},
	{pdfgen.PermPrintHQ, "print high resolution"},
}

// wantPermissions requires the file to grant exactly the permissions in want to the password. Extracting for
// accessibility is always granted (PDF 2.0 requires it, so PermAccessibility has no effect), and qpdf reports
// high resolution printing only when low resolution printing is allowed too.
func wantPermissions(t *testing.T, path, password string, want pdfgen.Permission) {
	t.Helper()
	_, perms := qpdfEncryption(t, path, password)
	for _, w := range qpdfWording {
		got, ok := perms[w.line]
		if !ok {
			t.Fatalf("qpdf does not report %q", w.line)
		}
		exp := want&w.perm != 0
		switch w.perm {
		case pdfgen.PermAccessibility:
			exp = true
		case pdfgen.PermPrintHQ:
			exp = want&(pdfgen.PermPrint|pdfgen.PermPrintHQ) == pdfgen.PermPrint|pdfgen.PermPrintHQ
		}
		if got != exp {
			t.Errorf("%q allowed = %v, want %v (permissions %d)", w.line, got, exp, want)
		}
	}
}

// encDoc is a one-page document with a line of text.
func encDoc(t *testing.T) *pdfgen.Document {
	t.Helper()
	d := newDoc(t)
	must(t, d.AddText("Confidential figures", pdfgen.Helvetica, 12))
	return d
}

// renderEnc renders d, writes the file to the temp directory and returns its path and its bytes.
func renderEnc(t *testing.T, d *pdfgen.Document) (string, []byte) {
	t.Helper()
	pdf, err := d.Render()
	must(t, err)
	return encFile(t, pdf), pdf
}

func TestEncryptionUserAndOwnerPasswords(t *testing.T) {
	d := encDoc(t)
	must(t, d.SetEncryption("user-pw", "owner-pw"))
	path, pdf := renderEnc(t, d)
	if !bytes.Contains(pdf, []byte("/Encrypt")) {
		t.Fatal("no /Encrypt entry")
	}

	out, perms := qpdfEncryption(t, path, "user-pw")
	for _, want := range []string{"R = 6", "Supplied password is user password", "stream encryption method: AESv3", "string encryption method: AESv3", "file encryption method: AESv3"} {
		contains(t, out, want)
	}
	// No permissions argument means all of them.
	for _, w := range qpdfWording {
		if !perms[w.line] {
			t.Errorf("%q is not allowed by default", w.line)
		}
	}
	out, _ = qpdfEncryption(t, path, "owner-pw")
	contains(t, out, "Supplied password is owner password")

	if !qpdfOpens(t, path, "user-pw") || !qpdfOpens(t, path, "owner-pw") {
		t.Error("qpdf --check does not open the file with the user or the owner password")
	}
	for _, bad := range []string{"", "wrong", "user-p", "user-pw ", "OWNER-PW"} {
		if qpdfOpens(t, path, bad) {
			t.Errorf("qpdf opens the file with the password %q", bad)
		}
	}
}

type permCase struct {
	name string
	args []pdfgen.Permission
	want pdfgen.Permission
}

func TestEncryptionPermissionSubsets(t *testing.T) {
	cases := []permCase{
		{"none given is all", nil, pdfgen.PermAll},
		{"zero is none", []pdfgen.Permission{0}, 0},
		{"print and copy", []pdfgen.Permission{pdfgen.PermPrint, pdfgen.PermCopy}, pdfgen.PermPrint | pdfgen.PermCopy},
		{"print and copy as one value", []pdfgen.Permission{pdfgen.PermPrint | pdfgen.PermCopy}, pdfgen.PermPrint | pdfgen.PermCopy},
		{"all but copy", []pdfgen.Permission{pdfgen.PermAll &^ pdfgen.PermCopy}, pdfgen.PermAll &^ pdfgen.PermCopy},
		{"all", []pdfgen.Permission{pdfgen.PermAll}, pdfgen.PermAll},
		{"print and print high resolution", []pdfgen.Permission{pdfgen.PermPrint, pdfgen.PermPrintHQ}, pdfgen.PermPrint | pdfgen.PermPrintHQ},
	}
	for _, w := range qpdfWording {
		cases = append(cases, permCase{"only " + w.line, []pdfgen.Permission{w.perm}, w.perm})
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			d := encDoc(t)
			must(t, d.SetEncryption("user-pw", "owner-pw", c.args...))
			path, _ := renderEnc(t, d)
			wantPermissions(t, path, "user-pw", c.want)
		})
	}
}

// pEntry is the "P = n" line of a qpdf report: the /P entry of the file.
func pEntry(t *testing.T, report string) string {
	t.Helper()
	for _, line := range strings.Split(report, "\n") {
		if strings.HasPrefix(line, "P = ") {
			return line
		}
	}
	t.Fatalf("no P entry in\n%s", report)
	return ""
}

func TestEncryptionAccessibilityFlagHasNoEffect(t *testing.T) {
	// The right is always granted, so asking for it or not gives the same /P.
	var entries []string
	for _, perms := range [][]pdfgen.Permission{
		{pdfgen.PermPrint},
		{pdfgen.PermPrint, pdfgen.PermAccessibility},
		{pdfgen.PermPrint | pdfgen.PermAccessibility},
	} {
		d := encDoc(t)
		must(t, d.SetEncryption("user-pw", "owner-pw", perms...))
		path, _ := renderEnc(t, d)
		out, granted := qpdfEncryption(t, path, "user-pw")
		if !granted["extract for accessibility"] {
			t.Errorf("accessibility is not granted for %v", perms)
		}
		entries = append(entries, pEntry(t, out))
	}
	if entries[0] != entries[1] || entries[0] != entries[2] {
		t.Errorf("the /P entry depends on the accessibility flag: %q", entries)
	}

	// Nor does it make permissions restricted: all the other flags are an unrestricted file, which an empty
	// owner password may have and an empty user password may not.
	notAccessibility := pdfgen.PermAll &^ pdfgen.PermAccessibility
	d := encDoc(t)
	must(t, d.SetEncryption("user-pw", "", notAccessibility))
	wantError(t, d.SetEncryption("", "owner-pw", notAccessibility), -4, "")
}

func TestEncryptionRefusalsKeepTheEarlierSetting(t *testing.T) {
	long := strings.Repeat("x", 128)
	cases := []struct {
		name        string
		user, owner string
		perms       []pdfgen.Permission
		code        int
		msg         string
	}{
		{"both passwords empty", "", "", nil, -4, "protect nothing"},
		{"empty user password, all permissions", "", "owner-pw", nil, -4, "protect nothing"},
		{"empty user password, all but accessibility", "", "owner-pw", []pdfgen.Permission{pdfgen.PermAll &^ pdfgen.PermAccessibility}, -4, "protect nothing"},
		{"restricted permissions, empty owner", "u", "", []pdfgen.Permission{pdfgen.PermPrint}, -4, "bind nobody"},
		{"no permissions, empty owner", "u", "", []pdfgen.Permission{0}, -4, "bind nobody"},
		{"restricted permissions, owner equal to user", "same-pw", "same-pw", []pdfgen.Permission{pdfgen.PermPrint}, -4, "bind nobody"},
		{"tab in the user password", "a\tb", "own", nil, -4, "control character"},
		{"line feed in the owner password", "u", "o\nw", nil, -4, "control character"},
		{"escape in the user password", "a\x1bb", "own", nil, -4, "control character"},
		{"DEL in the user password", "a\x7fb", "own", nil, -4, "control character"},
		{"C1 control in the owner password", "u", "o\u0085w", nil, -4, "control character"},
		{"user password of 128 bytes", long, "own", nil, -3, "128 bytes"},
		{"owner password of 128 bytes", "u", long, nil, -3, "128 bytes"},
		{"user password of 64 two-byte characters", strings.Repeat("\u00e9", 64), "own", nil, -3, "128 bytes"},
		{"user password not UTF-8", "\xff\xfe", "own", nil, -2, "UTF-8"},
		{"owner password not UTF-8", "u", "a\xc3", nil, -2, "UTF-8"},
		{"permissions above 255", "u", "own", []pdfgen.Permission{256}, -3, "permissions"},
		{"a flag and a value above 255", "u", "own", []pdfgen.Permission{pdfgen.PermPrint, 512}, -3, "permissions"},
		{"negative permissions", "u", "own", []pdfgen.Permission{-1}, -3, "permissions"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			d := encDoc(t)
			must(t, d.SetEncryption("first-pw", "owner-pw", pdfgen.PermPrint))
			wantError(t, d.SetEncryption(c.user, c.owner, c.perms...), c.code, c.msg)

			// The first setting still holds: its password opens the file with print only, and nothing else does.
			path, _ := renderEnc(t, d)
			if qpdfOpens(t, path, "") || c.user != "first-pw" && qpdfOpens(t, path, c.user) {
				t.Error("the refused call replaced the first setting")
			}
			wantPermissions(t, path, "first-pw", pdfgen.PermPrint)
			out, _ := qpdfEncryption(t, path, "owner-pw")
			contains(t, out, "Supplied password is owner password")
		})
	}
}

func TestEncryptionRejectsNULInAPasswordBeforeTheNativeCall(t *testing.T) {
	// Sent to the native library, "ab\x00cd" would be the password "ab", and "\x00pw" the empty one that anyone
	// can use. Each call must leave the first setting alone.
	cases := []struct{ name, user, owner string }{
		{"user password", "ab\x00cd", "owner-pw"},
		{"owner password", "user-pw", "ab\x00cd"},
		{"user password starting with NUL", "\x00secret", "owner-pw"},
		{"owner password ending with NUL", "user-pw", "secret\x00"},
		{"both", "a\x00b", "c\x00d"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			d := encDoc(t)
			must(t, d.SetEncryption("first-pw", "first-owner"))
			err := d.SetEncryption(c.user, c.owner)
			var native *pdfgen.Error
			if err == nil || errors.As(err, &native) {
				t.Fatalf("err = %v, want a plain error from the Go argument check", err)
			}
			contains(t, err.Error(), "NUL")

			path, _ := renderEnc(t, d)
			if !qpdfOpens(t, path, "first-pw") {
				t.Error("the first password no longer opens the file")
			}
			for _, leaked := range []string{"", "ab", "secret", "a", "c"} {
				if qpdfOpens(t, path, leaked) {
					t.Errorf("the password %q opens the file", leaked)
				}
			}
		})
	}
}

func TestEncryptionRefusesPdfaAtRender(t *testing.T) {
	d, font := pdfaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	must(t, d.SetEncryption("user-pw", "owner-pw"))
	_, err := d.Render()
	wantError(t, err, -4, "PDF/A")

	// Only the encryption is at fault: without it the document renders.
	must(t, d.ClearEncryption())
	pdf, err := d.Render()
	must(t, err)
	if bytes.Contains(pdf, []byte("/Encrypt")) {
		t.Error("encryption is cleared but the file has /Encrypt")
	}
}

func TestEncryptionCombinesWithPdfUa(t *testing.T) {
	// PDF/UA needs no permission for assistive technology: PDF 2.0 always grants it.
	d, font := pdfuaDocument(t)
	must(t, d.AddTextWithFont("ABC", font, 12))
	must(t, d.SetEncryption("user-pw", "owner-pw", pdfgen.PermPrint))
	path, _ := renderEnc(t, d)
	wantPermissions(t, path, "user-pw", pdfgen.PermPrint)
	text := decryptedQDF(t, path, "user-pw")
	for _, want := range []string{"/StructTreeRoot", "pdfuaid:part", "/Lang (en-GB)"} {
		contains(t, text, want)
	}
}

func TestClearEncryptionSwitchesItOff(t *testing.T) {
	plain, err := encDoc(t).Render()
	must(t, err)
	if bytes.Contains(plain, []byte("/Encrypt")) {
		t.Fatal("a document that never set encryption has /Encrypt")
	}

	d := encDoc(t)
	must(t, d.SetEncryption("user-pw", "owner-pw", pdfgen.PermPrint))
	_, locked := renderEnc(t, d)
	if !bytes.Contains(locked, []byte("/Encrypt")) {
		t.Fatal("no /Encrypt entry while encryption is on")
	}

	must(t, d.ClearEncryption())
	path, off := renderEnc(t, d)
	if bytes.Contains(off, []byte("/Encrypt")) {
		t.Error("/Encrypt after ClearEncryption")
	}
	if !bytes.Equal(off, plain) {
		t.Error("a document that had its encryption cleared renders differently from one that never had any")
	}
	status, out := qpdf(t, "--show-encryption", path)
	if status != 0 || !strings.Contains(out, "File is not encrypted") {
		t.Errorf("qpdf --show-encryption: exit %d\n%s", status, out)
	}
	if !qpdfOpens(t, path, "") {
		t.Error("the cleared file needs a password")
	}

	// Clearing a document that has none is not an error, and encryption can be switched on again.
	must(t, d.ClearEncryption())
	must(t, d.SetEncryption("again-pw", "owner-pw"))
	path, _ = renderEnc(t, d)
	if !qpdfOpens(t, path, "again-pw") || qpdfOpens(t, path, "") {
		t.Error("encryption set again after ClearEncryption does not apply")
	}
}

// dropLast is s without its last character.
func dropLast(s string) string {
	r := []rune(s)
	return string(r[:len(r)-1])
}

func TestEncryptionPasswordsAreUsedWhole(t *testing.T) {
	cases := []struct{ name, user, owner string }{
		{"non-ASCII", "caf\u00e9", "\u4e2d\u6587pw"},
		{"127 bytes", strings.Repeat("a", 127), strings.Repeat("b", 127)},
		{"punctuation", "a b#%\\()", "o w#%\\()"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			d := encDoc(t)
			must(t, d.SetEncryption(c.user, c.owner))
			path, _ := renderEnc(t, d)
			out, _ := qpdfEncryption(t, path, c.user)
			contains(t, out, "Supplied password is user password")
			out, _ = qpdfEncryption(t, path, c.owner)
			contains(t, out, "Supplied password is owner password")
			// A shorter password does not open the file: the password is not cut.
			for _, prefix := range []string{dropLast(c.user), dropLast(c.owner)} {
				if qpdfOpens(t, path, prefix) {
					t.Errorf("the prefix %q opens the file", prefix)
				}
			}
		})
	}
}

func TestEncryptionEmptyPasswords(t *testing.T) {
	// An empty user password with restrictions and an owner password is a file anyone can open but only the
	// owner can change.
	d := encDoc(t)
	must(t, d.SetEncryption("", "owner-pw", pdfgen.PermPrint))
	path, _ := renderEnc(t, d)
	if !qpdfOpens(t, path, "") {
		t.Error("the file with an empty user password needs a password")
	}
	wantPermissions(t, path, "", pdfgen.PermPrint)
	out, _ := qpdfEncryption(t, path, "owner-pw")
	contains(t, out, "Supplied password is owner password")
	if qpdfOpens(t, path, "wrong") {
		t.Error("a wrong password opens the file")
	}

	// An empty owner password means the user password, with every permission.
	d = encDoc(t)
	must(t, d.SetEncryption("user-pw", ""))
	path, _ = renderEnc(t, d)
	if !qpdfOpens(t, path, "user-pw") || qpdfOpens(t, path, "") {
		t.Error("with an empty owner password the user password alone must open the file")
	}
	wantPermissions(t, path, "user-pw", pdfgen.PermAll)
}

var idEntry = regexp.MustCompile(`(?m)^ */ID \[.*$`)

// decryptedQDF is the file decompressed and decrypted, as text, without the /ID: that is derived from the bytes
// of the file, which hold the random IVs of an encrypted one.
func decryptedQDF(t *testing.T, path, password string) string {
	t.Helper()
	tmp := path + ".qdf"
	status, out := qpdf(t, "--qdf", "--object-streams=disable", "--decrypt", "--password="+password, path, tmp)
	if status != 0 && status != 3 {
		t.Fatalf("qpdf --qdf --decrypt: %s", out)
	}
	data, err := os.ReadFile(tmp)
	must(t, err)
	os.Remove(tmp)
	return idEntry.ReplaceAllString(string(data), "")
}

// report builds the same document every time: strings, streams, a font, an image, a table and annotations.
func report(t *testing.T, d *pdfgen.Document) {
	t.Helper()
	must(t, d.SetMetadata(pdfgen.MetadataTitle, "Quarterly report"))
	must(t, d.SetMetadata(pdfgen.MetadataAuthor, "Zo\u00eb Marsh"))
	must(t, d.AddText("Revenue grew by 12 percent.", pdfgen.Helvetica, 12))
	must(t, d.LinkLastToURI("https://example.com/report"))
	f, err := d.AddFont(loadFont(t))
	must(t, err)
	must(t, d.AddTextWithFont("ABC W", f, 14))
	tbl, err := pdfgen.NewTable([]float32{120, 80}, 10)
	must(t, err)
	defer tbl.Close()
	must(t, tbl.SetHeader("Region", "Sales"))
	must(t, tbl.AddRow("North", "120"))
	must(t, tbl.AddRow("South", "98"))
	must(t, d.AddTable(tbl))
	must(t, d.AddRawImage(4, 4, 3, gradient(4, 4, 3), 50))
	must(t, d.AnnotateLast(pdfgen.AnnotNote, "Check this figure"))
}

func TestEncryptedFileDecryptsToThePlainDocument(t *testing.T) {
	plain := newDoc(t)
	report(t, plain)
	plainPDF, err := plain.Render()
	must(t, err)
	want := decryptedQDF(t, encFile(t, plainPDF), "")
	contains(t, want, "(Revenue grew by 12 percent.) Tj")

	enc := newDoc(t)
	report(t, enc)
	must(t, enc.SetEncryption("user-pw", "owner-pw", pdfgen.PermPrint))
	path, encPDF := renderEnc(t, enc)

	// The title is a literal string in the plain file and must not be readable in the encrypted one.
	if !bytes.Contains(plainPDF, []byte("Quarterly report")) {
		t.Fatal("the plain file does not hold the title as a string")
	}
	for _, secret := range []string{"Quarterly report", "Zo\u00eb Marsh", "Check this figure", "example.com"} {
		if bytes.Contains(encPDF, []byte(secret)) {
			t.Errorf("the encrypted file holds %q in the clear", secret)
		}
	}
	for _, password := range []string{"user-pw", "owner-pw"} {
		if got := decryptedQDF(t, path, password); got != want {
			t.Errorf("the file decrypted with %q differs from the plain document\n%s", password, firstDifference(want, got))
		}
	}
}

// firstDifference describes where two texts first differ.
func firstDifference(want, got string) string {
	wl, gl := strings.Split(want, "\n"), strings.Split(got, "\n")
	for i := 0; i < len(wl) && i < len(gl); i++ {
		if wl[i] != gl[i] {
			return "line " + strconv.Itoa(i+1) + ":\n want " + wl[i] + "\n got  " + gl[i]
		}
	}
	return "one text is a prefix of the other"
}

func TestEncryptionClosedDocument(t *testing.T) {
	d, err := pdfgen.NewDocument()
	must(t, err)
	d.Close()
	for name, got := range map[string]error{
		"SetEncryption":          d.SetEncryption("user-pw", "owner-pw"),
		"SetEncryption with NUL": d.SetEncryption("a\x00b", "owner-pw"),
		"ClearEncryption":        d.ClearEncryption(),
	} {
		if got != pdfgen.ErrClosed {
			t.Errorf("%s on a closed document = %v, want ErrClosed", name, got)
		}
	}
	var nilDoc *pdfgen.Document
	if got := nilDoc.SetEncryption("user-pw", "owner-pw"); got != pdfgen.ErrClosed {
		t.Errorf("SetEncryption on a nil document = %v, want ErrClosed", got)
	}
	if got := nilDoc.ClearEncryption(); got != pdfgen.ErrClosed {
		t.Errorf("ClearEncryption on a nil document = %v, want ErrClosed", got)
	}
}
