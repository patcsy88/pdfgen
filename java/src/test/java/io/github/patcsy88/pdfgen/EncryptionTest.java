package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.OUT;
import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.contains;
import static io.github.patcsy88.pdfgen.Support.qpdf;
import static io.github.patcsy88.pdfgen.Support.render;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertNotEquals;
import static org.testng.Assert.assertSame;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;
import org.testng.annotations.Test;

/**
 * AES-256 encryption, read back by qpdf: it opens the files with a password, reports the revision, the cipher and the
 * permissions, and decrypts them. The encrypted files are written as {@code .out}, not {@code .pdf}: the Arlington
 * check over test-output/ walks {@code .pdf} files and cannot read one that needs a password. Passwords reach qpdf in
 * a file, as bytes, so the platform's argument encoding cannot change one.
 */
public class EncryptionTest {
    private static final Path FIXTURE = Path.of("..", "ffi", "tests", "fixtures", "pdfgen-test.ttf")
            .toAbsolutePath().normalize();
    private static final String USER = "user pw";
    private static final String OWNER = "owner pw";
    private static final Set<Permission> PRINT = EnumSet.of(Permission.PRINT);
    /** What qpdf calls each permission, in the order it prints them. */
    private static final String[] PERMISSION_LINES = {"print low resolution", "print high resolution",
        "extract for any purpose", "extract for accessibility", "modify annotations", "modify forms",
        "modify document assembly", "modify other", "modify anything"};

    private static byte[] fontBytes() {
        try {
            return Files.readAllBytes(FIXTURE);
        } catch (IOException e) {
            throw new IllegalStateException("fixture font missing: " + FIXTURE, e);
        }
    }

    /** The bytes of a password; null (no password) stays null. */
    private static byte[] b(String password) {
        return password == null ? null : password.getBytes(StandardCharsets.UTF_8);
    }

    private static Path file(String name, byte[] pdf) throws IOException {
        Path path = OUT.resolve(name + ".out");
        Files.write(path, pdf);
        return path;
    }

    /** Runs qpdf with the password (raw bytes in a file; null: none given, which qpdf takes as the empty one). */
    private static Support.Result qpdfAs(byte[] password, String... args) throws IOException {
        if (password == null) {
            return qpdf(args);
        }
        Path pw = Files.createTempFile(OUT, "password-", ".out");
        try {
            Files.write(pw, password);
            String[] all = new String[args.length + 1];
            all[0] = "--password-file=" + pw;
            System.arraycopy(args, 0, all, 1, args.length);
            return qpdf(all);
        } finally {
            Files.deleteIfExists(pw);
        }
    }

    private static void opens(Path path, byte[] password) throws IOException {
        Support.Result r = qpdfAs(password, "--check", path.toString());
        assertEquals(r.status(), 0, "qpdf --check exited " + r.status() + ":\n" + r.output());
        assertTrue(r.output().contains("No syntax or stream encoding errors found"), r.output());
    }

    private static void refuses(Path path, byte[] password) throws IOException {
        Support.Result r = qpdfAs(password, "--check", path.toString());
        assertNotEquals(r.status(), 0, "qpdf opened the file with " + (password == null ? "no password" : "a wrong one"));
        assertTrue(r.output().contains("invalid password"), r.output());
    }

    private record Info(String output, Map<String, String> values) {
        boolean allowed(String line) {
            String v = values.get(line);
            assertTrue("allowed".equals(v) || "not allowed".equals(v), line + " is " + v + ":\n" + output);
            return v.equals("allowed");
        }
    }

    /** {@code qpdf --show-encryption}: its text and its {@code key: value} and {@code key = value} lines. */
    private static Info show(Path path, byte[] password) throws IOException {
        Support.Result r = qpdfAs(password, "--show-encryption", path.toString());
        assertEquals(r.status(), 0, r.output());
        Map<String, String> values = new HashMap<>();
        for (String line : r.output().split("\n")) {
            int colon = line.indexOf(": ");
            int equals = line.indexOf(" = ");
            if (colon >= 0) {
                values.put(line.substring(0, colon), line.substring(colon + 2).trim());
            } else if (equals >= 0) {
                values.put(line.substring(0, equals), line.substring(equals + 3).trim());
            }
        }
        return new Info(r.output(), values);
    }

    /** What qpdf shows for a user who holds exactly {@code set}. */
    private static boolean granted(Set<Permission> set, String line) {
        return switch (line) {
            case "print low resolution" -> set.contains(Permission.PRINT);
            // qpdf calls it high resolution when both bits are set.
            case "print high resolution" -> set.contains(Permission.PRINT) && set.contains(Permission.PRINT_HQ);
            case "extract for any purpose" -> set.contains(Permission.COPY);
            // Bit 10 is always set, whatever the set says.
            case "extract for accessibility" -> true;
            case "modify annotations" -> set.contains(Permission.ANNOTATE);
            case "modify forms" -> set.contains(Permission.FILL_FORMS);
            case "modify document assembly" -> set.contains(Permission.ASSEMBLE);
            case "modify other" -> set.contains(Permission.MODIFY);
            case "modify anything" -> set.containsAll(EnumSet.of(Permission.MODIFY, Permission.ANNOTATE,
                    Permission.FILL_FORMS, Permission.ASSEMBLE));
            default -> throw new IllegalArgumentException(line);
        };
    }

    private static void assertPermissions(Info info, Set<Permission> set) {
        for (String line : PERMISSION_LINES) {
            assertEquals(info.allowed(line), granted(set, line), set + ": " + line + "\n" + info.output());
        }
    }

    private static PdfException refused(int code, String fragment, Runnable call) {
        PdfException e = expectThrows(PdfException.class, call::run);
        assertEquals(e.code(), code, e.getMessage());
        assertTrue(e.getMessage().contains(fragment), e.getMessage());
        return e;
    }

    @Test
    public void theUserAndOwnerPasswordsOpenTheFileAndNothingElseDoes() throws IOException {
        byte[] pdf = render(d -> d.addText("Hello encrypted world").setEncryption(USER, OWNER, PRINT));
        assertTrue(contains(pdf, "/Encrypt".getBytes(StandardCharsets.ISO_8859_1)));
        Path path = file("encryption-passwords", pdf);

        opens(path, b(USER));
        opens(path, b(OWNER));
        Info asUser = show(path, b(USER));
        assertEquals(asUser.values().get("R"), "6", asUser.output());
        for (String what : new String[] {"stream", "string", "file"}) {
            assertEquals(asUser.values().get(what + " encryption method"), "AESv3", asUser.output());
        }
        assertTrue(asUser.output().contains("Supplied password is user password"), asUser.output());
        assertTrue(show(path, b(OWNER)).output().contains("Supplied password is owner password"));

        for (String wrong : new String[] {null, "wrong", "user p", "user pw ", "User pw", "owner p", "owner pw "}) {
            refuses(path, b(wrong));
        }
    }

    @Test
    public void aSubsetOfPermissionsIsAllowedAndTheRestAreNot() throws IOException {
        List<Set<Permission>> sets = new ArrayList<>();
        sets.add(EnumSet.of(Permission.PRINT, Permission.COPY));
        sets.add(EnumSet.noneOf(Permission.class));
        sets.add(EnumSet.of(Permission.PRINT, Permission.PRINT_HQ));
        sets.add(EnumSet.complementOf(EnumSet.of(Permission.ACCESSIBILITY)));
        for (Permission one : Permission.values()) {
            sets.add(EnumSet.of(one));
        }
        for (Set<Permission> set : sets) {
            Path path = file("encryption-permissions", render(d -> d.addText("x").setEncryption(USER, OWNER, set)));
            assertPermissions(show(path, b(USER)), set);
        }
    }

    @Test
    public void accessibilityIsAlwaysGrantedAndChangesNothing() throws IOException {
        for (Set<Permission> base : List.of(PRINT, EnumSet.noneOf(Permission.class),
                EnumSet.of(Permission.COPY, Permission.MODIFY, Permission.ANNOTATE),
                EnumSet.complementOf(EnumSet.of(Permission.ACCESSIBILITY)))) {
            Set<Permission> with = EnumSet.copyOf(base);
            with.add(Permission.ACCESSIBILITY);
            Info without = show(file("encryption-a11y", render(d -> d.addText("x").setEncryption(USER, OWNER, base))),
                    b(USER));
            Info withIt = show(file("encryption-a11y", render(d -> d.addText("x").setEncryption(USER, OWNER, with))),
                    b(USER));
            assertEquals(without.values().get("extract for accessibility"), "allowed", without.output());
            assertEquals(withIt.values().get("P"), without.values().get("P"), base + "\n" + without.output());
        }
        // All but ACCESSIBILITY is every bit: the same /P as all.
        Info allBut = show(file("encryption-a11y", render(d -> d.addText("x").setEncryption(USER, OWNER,
                EnumSet.complementOf(EnumSet.of(Permission.ACCESSIBILITY))))), b(USER));
        assertEquals(allBut.values().get("P"), "-4", allBut.output());
    }

    @Test
    public void twoArgumentsGrantEveryPermissionAndANullOwnerMeansTheUserPassword() throws IOException {
        Path path = file("encryption-all", render(d -> d.addText("x").setEncryption(USER, OWNER)));
        Info info = show(path, b(USER));
        assertPermissions(info, Permission.all());
        assertEquals(info.values().get("P"), "-4", info.output());
        opens(path, b(OWNER));
        refuses(path, null);

        Path shared = file("encryption-shared", render(d -> d.addText("x").setEncryption(USER, null)));
        opens(shared, b(USER));
        refuses(shared, null);
        refuses(shared, b(OWNER));

        // The same password for both is fine while nothing is restricted.
        opens(file("encryption-same", render(d -> d.addText("x").setEncryption(USER, USER))), b(USER));
    }

    @Test
    public void nullAndEmptyUserPasswordsBothMeanAnyoneCanOpenWithTheRestrictions() throws IOException {
        for (String user : new String[] {null, ""}) {
            Path path = file("encryption-open", render(d -> d.addText("x").setEncryption(user, OWNER, PRINT)));
            opens(path, null);
            opens(path, b(OWNER));
            assertPermissions(show(path, null), PRINT);
        }
    }

    @Test
    public void refusalsThrowPdfExceptionAndKeepTheEarlierSetting() throws IOException {
        String longest = "a".repeat(128);
        // 64 characters, 128 bytes: the limit counts UTF-8 bytes.
        String accents = "\u00e9".repeat(64);
        Set<Permission> none = EnumSet.noneOf(Permission.class);
        // ACCESSIBILITY is no restriction: all but it is still unrestricted.
        Set<Permission> allButAccessibility = EnumSet.complementOf(EnumSet.of(Permission.ACCESSIBILITY));
        Set<Permission> all = Permission.all();
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x").setEncryption("first", "owner", PRINT);

            // An empty user password with permissions that are not restricted: anyone could open the file with every
            // right.
            String noUser = "user password is empty";
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption("", "", all));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption(null, null, all));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption(null, "owner", all));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption("", "owner", all));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption(null, "owner", allButAccessibility));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption("", null));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption(null, "owner"));
            refused(Native.ERR_CORE, noUser, () -> doc.setEncryption("", ""));

            // Restricted permissions with an owner password that is empty, null or the user password: whoever opens
            // the file as the user is the owner too.
            String noOwner = "restricted but the owner password";
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption("u", "", PRINT));
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption("u", null, none));
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption("u", "u", PRINT));
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption(null, "", PRINT));
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption("", null, none));
            refused(Native.ERR_CORE, noOwner, () -> doc.setEncryption(null, null, PRINT));

            // A control character, other than the NUL that the wrapper refuses itself: C0, DEL and C1.
            String control = "control character";
            refused(Native.ERR_CORE, control, () -> doc.setEncryption("\t", "owner", PRINT));
            refused(Native.ERR_CORE, control, () -> doc.setEncryption("first", "\t", PRINT));
            refused(Native.ERR_CORE, control, () -> doc.setEncryption("a\u007fb", "owner", PRINT));
            refused(Native.ERR_CORE, control, () -> doc.setEncryption("first", "a\u0085b", PRINT));
            refused(Native.ERR_CORE, control, () -> doc.setEncryption("pw\n", "owner"));

            refused(Native.ERR_ARG, "128 bytes", () -> doc.setEncryption(longest, "owner", PRINT));
            refused(Native.ERR_ARG, "128 bytes", () -> doc.setEncryption("u", longest, PRINT));
            refused(Native.ERR_ARG, "128 bytes", () -> doc.setEncryption(accents, "owner", PRINT));
            refused(Native.ERR_ARG, "128 bytes", () -> doc.setEncryption("u", longest));
            pdf = doc.render();
        }
        // None of the refusals changed the passwords or the permissions.
        Path path = file("encryption-refused", pdf);
        opens(path, b("first"));
        opens(path, b("owner"));
        for (String other : new String[] {null, "u", "pw", "\t", "a\u007fb"}) {
            refuses(path, b(other));
        }
        assertPermissions(show(path, b("first")), PRINT);
    }

    @Test
    public void aNulInAPasswordIsRejectedBeforeTheNativeCall() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x").setEncryption("first", "owner", PRINT);
            // Sent as C strings these would end at the NUL and set "ab", the empty password or "x": each call that
            // reached native would change what opens the file, or be refused by native as a PdfException.
            Runnable[] calls = {
                () -> doc.setEncryption("s3cr3t\0tail", "owner", PRINT),
                () -> doc.setEncryption("first", "s3cr3t\0tail", PRINT),
                () -> doc.setEncryption("s3cr3t\0tail", "owner"),
                () -> doc.setEncryption("first", "s3cr3t\0tail"),
                () -> doc.setEncryption("\0abc", "x", PRINT),
                () -> doc.setEncryption("\0", null, Permission.all()),
            };
            for (Runnable call : calls) {
                IllegalArgumentException e = expectThrows(IllegalArgumentException.class, call::run);
                assertTrue(e.getMessage().contains("NUL"), e.getMessage());
                assertFalse(e.getMessage().contains("s3cr3t"), "the message repeats the password");
            }
            // An unpaired surrogate would be encoded as '?': a different password, so it is refused too.
            IllegalArgumentException e = expectThrows(IllegalArgumentException.class,
                    () -> doc.setEncryption("ab\ud800", "owner", PRINT));
            assertTrue(e.getMessage().contains("surrogate"), e.getMessage());
            expectThrows(IllegalArgumentException.class, () -> doc.setEncryption("first", "ab\udc00"));
            pdf = doc.render();
        }
        Path path = file("encryption-nul", pdf);
        opens(path, b("first"));
        opens(path, b("owner"));
        for (String weaker : new String[] {null, "s3cr3t", "ab", "x", "ab?"}) {
            refuses(path, b(weaker));
        }
        assertPermissions(show(path, b("first")), PRINT);
    }

    @Test
    public void thePasswordLimitIs127BytesOfUtf8() throws IOException {
        String ascii = "a".repeat(127);
        // 64 characters, 127 bytes.
        String accents = "\u00e9".repeat(63) + "a";
        for (String password : new String[] {ascii, accents}) {
            Path path = file("encryption-longest", render(d -> d.addText("x").setEncryption(password, OWNER)));
            opens(path, b(password));
        }
    }

    @Test
    public void nonAsciiPasswordsAreUtf8() throws IOException {
        String user = "caf\u00e9";
        String owner = "\u00dcber-\u4e2d\u6587";
        Path path = file("encryption-utf8", render(d -> d.addText("x").setEncryption(user, owner, PRINT)));
        opens(path, user.getBytes(StandardCharsets.UTF_8));
        opens(path, owner.getBytes(StandardCharsets.UTF_8));
        refuses(path, "cafe".getBytes(StandardCharsets.UTF_8));
    }

    @Test
    public void pdfaCannotBeEncryptedAndRendersAgainOnceTheEncryptionIsCleared() {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPdfa(PdfaLevel.A4).setMetadata(MetadataField.LANGUAGE, "en-GB")
                    .setMetadata(MetadataField.TITLE, "PDF/A from Java")
                    .setMetadata(MetadataField.CREATED, "2026-11-29T14:45:26+08:00");
            doc.addText("ABC", doc.addFont(fontBytes()), 12f);
            byte[] plain = doc.render();

            // The setting is accepted; render reports the conflict, with the reason.
            assertSame(doc.setEncryption(USER, OWNER), doc);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("PDF/A"), e.getMessage());
            assertSame(doc.setEncryption(USER, OWNER, PRINT), doc);
            expectThrows(PdfException.class, doc::render);

            doc.clearEncryption();
            assertEquals(doc.render(), plain);
        }
    }

    @Test
    public void pdfUaRendersEncryptedWhateverThePermissions() throws IOException {
        try (PdfDocument doc = new PdfDocument()) {
            doc.setPdfUa(PdfUaLevel.UA2).setMetadata(MetadataField.LANGUAGE, "en-GB")
                    .setMetadata(MetadataField.TITLE, "PDF/UA from Java");
            doc.addText("ABC DEA", doc.addFont(fontBytes()), 18f).headingLast(1);
            assertTrue(doc.render().length > 0);

            // Bit 10 is always set, so even a restricted set gives a file that assistive technology can read.
            for (Set<Permission> set : List.of(PRINT, EnumSet.noneOf(Permission.class),
                    EnumSet.complementOf(EnumSet.of(Permission.ACCESSIBILITY)), Permission.all())) {
                doc.setEncryption(USER, OWNER, set);
                Path path = file("encryption-pdfua", doc.render());
                opens(path, b(USER));
                assertPermissions(show(path, b(USER)), set);
                assertTrue(qdf(path, b(USER)).contains("/StructTreeRoot"), "the decrypted file is tagged");
            }

            doc.setEncryption(USER, OWNER);
            opens(file("encryption-pdfua-all", doc.render()), b(USER));
        }
    }

    @Test
    public void clearingEncryptionRendersTheFileInTheClearAsIfItWasNeverSet() throws IOException {
        Consumer<PdfDocument> build = d -> d.addText("Plain after clear").addText("two");
        byte[] plain = render(build);
        // Never set, and cleared with nothing set: the same bytes.
        assertEquals(render(d -> {
            build.accept(d);
            d.clearEncryption();
        }), plain);

        byte[] cleared = render(d -> {
            build.accept(d);
            assertSame(d.setEncryption(USER, OWNER, PRINT).clearEncryption(), d);
        });
        assertEquals(cleared, plain);
        assertFalse(contains(cleared, "/Encrypt".getBytes(StandardCharsets.ISO_8859_1)));
        Path path = checked("encryption-cleared.pdf", cleared);
        Info info = show(path, null);
        assertTrue(info.output().contains("File is not encrypted"), info.output());

        // Off and on again: the settings do not stick.
        try (PdfDocument doc = new PdfDocument()) {
            build.accept(doc);
            doc.setEncryption(USER, OWNER, PRINT);
            assertTrue(contains(doc.render(), "/Encrypt".getBytes(StandardCharsets.ISO_8859_1)));
            doc.clearEncryption();
            assertFalse(contains(doc.render(), "/Encrypt".getBytes(StandardCharsets.ISO_8859_1)));
            doc.setEncryption("again", OWNER, PRINT);
            Path again = file("encryption-again", doc.render());
            opens(again, b("again"));
            refuses(again, b(USER));
        }
    }

    private static void report(PdfDocument d) {
        d.setMetadata(MetadataField.TITLE, "Quarterly report \u00e9").setMetadata(MetadataField.AUTHOR, "Zo\u00eb");
        d.addBookmark("Summary", 1).addText("Quarterly report", Font.HELVETICA_BOLD, 20);
        d.linkLastToUri("https://example.com/report");
        d.annotateLast(PdfAnnotKind.NOTE, "Check the totals");
        d.addText("Caf\u00e9 menu: the quick brown fox");
        try (PdfTable table = new PdfTable(new float[] {80, 120}, 10)) {
            table.setHeader("Region", "Total").addRow("North", "1200");
            d.addTable(table);
        }
        d.addRawImage(8, 8, 3, Support.gradient(8, 8, 3), 60f);
        d.addTextField("name", "Zo\u00eb");
        d.addPageBreak();
        d.addText("Page two");
    }

    /** The QDF of the file, decrypted with {@code password}, without the trailer lines that differ by design. */
    private static String qdf(Path path, byte[] password) throws IOException {
        Path out = Files.createTempFile(OUT, "decrypted-", ".qdf");
        try {
            List<String> args = new ArrayList<>(List.of("--qdf", "--object-streams=disable"));
            if (password != null) {
                args.add("--decrypt");
            }
            args.add(path.toString());
            args.add(out.toString());
            Support.Result r = qpdfAs(password, args.toArray(new String[0]));
            assertEquals(r.status(), 0, r.output());
            StringBuilder kept = new StringBuilder();
            for (String line : Files.readString(out, StandardCharsets.ISO_8859_1).split("\n", -1)) {
                String bare = line.stripLeading();
                // The /ID is derived from the bytes written, which hold random IVs; /Encrypt is the dictionary.
                if (!bare.startsWith("/ID ") && !bare.startsWith("/Encrypt ")) {
                    kept.append(line).append('\n');
                }
            }
            return kept.toString();
        } finally {
            Files.deleteIfExists(out);
        }
    }

    @Test
    public void theDecryptedFileIsThePlainFile() throws IOException {
        Path plainPath = file("encryption-report-plain", render(EncryptionTest::report));
        String plain = qdf(plainPath, null);
        // The comparison below is not empty: the page text is in it, and so are the strings of the annotation, the
        // link and the field.
        for (String shown : new String[] {"(Quarterly report) Tj", "(Page two) Tj", "/Contents (Check the totals)",
            "https://example.com/report", "/V <feff005a006f00eb>"}) {
            assertTrue(plain.contains(shown), shown);
        }

        byte[] encrypted = render(d -> {
            report(d);
            d.setEncryption(USER, OWNER, EnumSet.of(Permission.PRINT, Permission.COPY));
        });
        Path path = file("encryption-report", encrypted);
        assertEquals(qdf(path, b(USER)), plain);
        assertEquals(qdf(path, b(OWNER)), plain);
    }

    @Test
    public void nullPermissionsAreRejectedAndAClosedDocumentThrows() throws IOException {
        byte[] pdf;
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x").setEncryption("first", "owner", PRINT);
            expectThrows(NullPointerException.class, () -> doc.setEncryption("u", "o", null));
            Set<Permission> withNull = new HashSet<>(Arrays.asList(Permission.PRINT, null));
            expectThrows(NullPointerException.class, () -> doc.setEncryption("u", "o", withNull));
            pdf = doc.render();
        }
        Path path = file("encryption-null-permissions", pdf);
        opens(path, b("first"));
        refuses(path, b("u"));

        PdfDocument closed = new PdfDocument();
        closed.close();
        expectThrows(IllegalStateException.class, () -> closed.setEncryption("u", "o", PRINT));
        expectThrows(IllegalStateException.class, () -> closed.setEncryption("u", "o"));
        expectThrows(IllegalStateException.class, closed::clearEncryption);
    }
}
