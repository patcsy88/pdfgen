using System.Text;
using Xunit;

namespace PdfGen.Tests;

// PdfDocument.SetEncryption and ClearEncryption, read back with qpdf. The files are scratch files in the temp
// directory, not in the build output directory: CI runs the Arlington checks over every .pdf there, and none of them
// reads an encrypted file. Scratch files end in .pdf or .qdf (qpdf 12 under AppArmor refuses other extensions).
public partial class PdfTests
{
    private const string UserPw = "user pw";
    private const string OwnerPw = "owner pw";
    private const string FirstUser = "first user";
    private const string FirstOwner = "first owner";
    private const PdfPermissions FirstPermissions = PdfPermissions.Print | PdfPermissions.Copy;

    private sealed class Scratch : IDisposable
    {
        private readonly List<string> _files = new();

        public string NewPath(string extension)
        {
            var path = Path.Combine(Path.GetTempPath(), "pdfgen-enc-" + Guid.NewGuid().ToString("N") + extension);
            _files.Add(path);
            return path;
        }

        public string Pdf(byte[] bytes)
        {
            var path = NewPath(".pdf");
            File.WriteAllBytes(path, bytes);
            return path;
        }

        public void Dispose()
        {
            foreach (var f in _files) File.Delete(f);
        }
    }

    private static PdfDocument SmallDocument()
    {
        var doc = new PdfDocument();
        doc.SetMetadata(PdfMetadataField.Title, "Secret title")
           .AddText("Quarterly Report", PdfFont.HelveticaBold, 20f)
           .AddText("Hello (world) caf\u00e9, page one.")
           .AddPageBreak()
           .AddText("Page two.");
        return doc;
    }

    private static byte[] RenderEncrypted(string? user, string? owner, PdfPermissions permissions = PdfPermissions.All)
    {
        using var doc = SmallDocument();
        doc.SetEncryption(user, owner, permissions);
        return doc.Render();
    }

    private static (int Exit, string Output) QpdfCheck(string path, string? password) =>
        password is null ? Qpdf("--check", path) : Qpdf("--check", "--password=" + password, path);

    private static void AssertOpens(string path, string? password)
    {
        var (exit, output) = QpdfCheck(path, password);
        Assert.True(exit == 0, $"qpdf --check with password {password ?? "(none)"} exited {exit}:\n{output}");
        Assert.Contains("No syntax or stream encoding errors found", output);
    }

    private static void AssertRefuses(string path, string? password)
    {
        var (exit, output) = QpdfCheck(path, password);
        Assert.True(exit != 0, $"qpdf --check opened the file with password {password ?? "(none)"}:\n{output}");
        Assert.Contains("invalid password", output);
    }

    // `qpdf --show-encryption`: the "key: value" and "key = value" lines as a map, and the whole output. qpdf exits 0
    // and says "Incorrect password supplied" when the password is wrong, so that is checked too.
    private static (Dictionary<string, string> Info, string Output) ShowEncryption(string path, string? password)
    {
        var (exit, output) = password is null
            ? Qpdf("--show-encryption", path)
            : Qpdf("--show-encryption", "--password=" + password, path);
        Assert.True(exit == 0, $"qpdf --show-encryption exited {exit}:\n{output}");
        Assert.DoesNotContain("Incorrect password", output);
        var info = new Dictionary<string, string>();
        foreach (var raw in output.Split('\n'))
        {
            var line = raw.TrimEnd('\r');
            var at = line.IndexOf(": ", StringComparison.Ordinal);
            var width = 2;
            if (at < 0)
            {
                at = line.IndexOf(" = ", StringComparison.Ordinal);
                width = 3;
            }
            if (at > 0) info[line[..at]] = line[(at + width)..];
        }
        return (info, output);
    }

    private static readonly string[] PermissionLines =
    {
        "print low resolution", "print high resolution", "extract for any purpose", "extract for accessibility",
        "modify annotations", "modify forms", "modify document assembly", "modify other", "modify anything",
    };

    // ISO 32000-2 Table 22: the bit of /P (counted from 1) of each flag. Bits 1 and 2 are clear, bits 7, 8 and 13 to
    // 32 are set, and bit 10 (accessibility) is always set: PDF 2.0 deprecates it and requires a writer to set it.
    private static readonly (PdfPermissions Flag, int Bit)[] PermissionBits =
    {
        (PdfPermissions.Print, 3), (PdfPermissions.Modify, 4), (PdfPermissions.Copy, 5), (PdfPermissions.Annotate, 6),
        (PdfPermissions.FillForms, 9), (PdfPermissions.Accessibility, 10), (PdfPermissions.Assemble, 11),
        (PdfPermissions.PrintHq, 12),
    };

    private static string PValue(PdfPermissions flags)
    {
        var p = 0xFFFFF0C0u | (1u << 9);
        foreach (var (flag, bit) in PermissionBits)
            if (flags.HasFlag(flag)) p |= 1u << (bit - 1);
        return unchecked((int)p).ToString();
    }

    // The QDF of `pdfPath` (decrypted with `password` if given): every stream in the clear, one entry per line, so two
    // files with the same content give the same text. The /ID and /Encrypt lines differ by design and are left out.
    private static string Qdf(Scratch files, string pdfPath, string? password)
    {
        var qdf = files.NewPath(".qdf");
        var args = new List<string> { "--qdf", "--object-streams=disable" };
        if (password is not null)
        {
            args.Add("--decrypt");
            args.Add("--password=" + password);
        }
        args.Add(pdfPath);
        args.Add(qdf);
        var (exit, output) = Qpdf(args.ToArray());
        Assert.True(exit == 0, $"qpdf --qdf exited {exit}:\n{output}");
        var kept = File.ReadAllText(qdf, Encoding.Latin1).Split('\n').Where(line =>
        {
            var t = line.TrimStart();
            return !t.StartsWith("/ID ", StringComparison.Ordinal) && !t.StartsWith("/Encrypt ", StringComparison.Ordinal);
        });
        return string.Join('\n', kept);
    }

    // A document that holds a valid setting, to see that a refused call left it alone.
    private static PdfDocument DocumentWithFirstSetting()
    {
        var doc = SmallDocument();
        doc.SetEncryption(FirstUser, FirstOwner, FirstPermissions);
        return doc;
    }

    private static void AssertFirstSettingHolds(PdfDocument doc, Scratch files, params string?[] mustNotOpen)
    {
        var path = files.Pdf(doc.Render());
        AssertOpens(path, FirstUser);
        AssertOpens(path, FirstOwner);
        AssertRefuses(path, null);
        foreach (var pw in mustNotOpen) AssertRefuses(path, pw);
        Assert.Equal(PValue(FirstPermissions), ShowEncryption(path, FirstUser).Info["P"]);
    }

    [Fact]
    public void EncryptedFileOpensWithTheUserAndOwnerPasswordsOnlyAndQpdfReportsRevision6Aes256()
    {
        using var files = new Scratch();
        using var doc = SmallDocument();
        Assert.Same(doc, doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print));
        var pdf = doc.Render();
        Assert.StartsWith("%PDF-2.0", Encoding.ASCII.GetString(pdf, 0, 8));
        var path = files.Pdf(pdf);

        AssertOpens(path, UserPw);
        AssertOpens(path, OwnerPw);
        foreach (var wrong in new string?[] { null, "", "wrong", "user", "user pw ", "User pw", "owner", "owner pw " })
            AssertRefuses(path, wrong);

        var (info, output) = ShowEncryption(path, UserPw);
        Assert.Equal("6", info["R"]);
        foreach (var key in new[] { "stream encryption method", "string encryption method", "file encryption method" })
            Assert.Equal("AESv3", info[key]);
        Assert.Contains("Supplied password is user password", output);
        Assert.Contains("Supplied password is owner password", ShowEncryption(path, OwnerPw).Output);
    }

    [Fact]
    public void PermissionSubsetIsAllowedAndTheOthersAreNotButAccessibilityAlwaysIs()
    {
        using var files = new Scratch();
        var path = files.Pdf(RenderEncrypted(UserPw, OwnerPw, PdfPermissions.Print | PdfPermissions.Copy));
        var (info, _) = ShowEncryption(path, UserPw);
        var allowed = new[] { "print low resolution", "extract for any purpose", "extract for accessibility" };
        foreach (var key in PermissionLines)
            Assert.Equal(allowed.Contains(key) ? "allowed" : "not allowed", info[key]);
        Assert.Equal(PValue(PdfPermissions.Print | PdfPermissions.Copy), info["P"]);
    }

    [Fact]
    public void EachPermissionFlagIsItsOwnBitOfPAndAccessibilityHasNoEffect()
    {
        using var files = new Scratch();
        string P(PdfPermissions permissions, bool defaultArgument = false)
        {
            using var doc = SmallDocument();
            if (defaultArgument) doc.SetEncryption(UserPw, OwnerPw);
            else doc.SetEncryption(UserPw, OwnerPw, permissions);
            return ShowEncryption(files.Pdf(doc.Render()), UserPw).Info["P"];
        }

        foreach (var (flag, _) in PermissionBits)
            Assert.Equal(PValue(flag), P(flag));
        Assert.Equal(PValue(PdfPermissions.None), P(PdfPermissions.None));

        // All is -4 (ISO 32000-2 Table 22), as is the default, and the accessibility flag changes nothing.
        Assert.Equal("-4", P(PdfPermissions.All));
        Assert.Equal("-4", P(PdfPermissions.None, defaultArgument: true));
        Assert.Equal("-4", P(PdfPermissions.All & ~PdfPermissions.Accessibility));
        Assert.Equal(P(PdfPermissions.None), P(PdfPermissions.Accessibility));
        Assert.Equal(P(PdfPermissions.Print), P(PdfPermissions.Print | PdfPermissions.Accessibility));
    }

    [Fact]
    public void NullAndEmptyPasswordsAreTheSameAndAnEmptyUserPasswordWithAnOwnerIsAPermissionsOnlyFile()
    {
        using var files = new Scratch();
        foreach (var empty in new string?[] { null, "" })
        {
            // Anyone opens it; the restrictions bind them; only the owner password lifts them.
            var path = files.Pdf(RenderEncrypted(empty, OwnerPw, PdfPermissions.Print));
            AssertOpens(path, null);
            AssertOpens(path, "");
            AssertOpens(path, OwnerPw);
            AssertRefuses(path, "wrong");
            var (info, output) = ShowEncryption(path, null);
            Assert.Contains("Supplied password is user password", output);
            Assert.Equal("allowed", info["print low resolution"]);
            Assert.Equal("not allowed", info["extract for any purpose"]);

            // An empty owner password with every right: the user password is the owner password too.
            path = files.Pdf(RenderEncrypted(UserPw, empty));
            AssertOpens(path, UserPw);
            AssertRefuses(path, null);
            AssertRefuses(path, "");
        }
    }

    [Fact]
    public void ConfigurationsThatDoNotProtectTheFileAreRefusedAndKeepTheEarlierSetting()
    {
        using var files = new Scratch();
        using var doc = DocumentWithFirstSetting();
        var unrestricted = PdfPermissions.All & ~PdfPermissions.Accessibility;
        var refusals = new (string? User, string? Owner, PdfPermissions Permissions)[]
        {
            // No password at all.
            (null, null, PdfPermissions.All), ("", "", PdfPermissions.All), (null, "", PdfPermissions.All),
            (null, null, PdfPermissions.Print),
            // An empty user password and every right: anyone can open it and do anything.
            (null, OwnerPw, PdfPermissions.All), ("", OwnerPw, PdfPermissions.All), ("", OwnerPw, unrestricted),
            // Restrictions that the owner password could not lift, or that the user password lifts too.
            (UserPw, null, PdfPermissions.Print), (UserPw, "", PdfPermissions.Print), (UserPw, "", PdfPermissions.None),
            (UserPw, UserPw, PdfPermissions.Print | PdfPermissions.Copy), (UserPw, UserPw, PdfPermissions.None),
        };
        foreach (var (user, owner, permissions) in refusals)
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetEncryption(user, owner, permissions));
            Assert.True(ex.Code == -4, $"({user}, {owner}, {permissions}): code {ex.Code}");
            Assert.Contains("bad encryption", ex.Message);
        }
        AssertFirstSettingHolds(doc, files, "", UserPw, OwnerPw);
    }

    [Fact]
    public void PasswordsWithControlCharactersAreRefusedAndKeepTheEarlierSetting()
    {
        using var files = new Scratch();
        using var doc = DocumentWithFirstSetting();
        foreach (var bad in new[] { "tab\tpw", "line\nbreak", "bell\a", "del\u007f", "next line\u0085" })
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetEncryption(bad, OwnerPw));
            Assert.Equal(-4, ex.Code);
            Assert.Equal(-4, Assert.Throws<PdfException>(() => doc.SetEncryption(UserPw, bad)).Code);
        }
        AssertFirstSettingHolds(doc, files, "tab\tpw", UserPw, OwnerPw);
    }

    [Fact]
    public void PasswordLimitIsInBytesAndPermissionsOutsideTheFlagsAreRefused()
    {
        using var files = new Scratch();
        using var doc = DocumentWithFirstSetting();
        var tooLong = new string('a', 128);
        var tooLongMultibyte = new string('\u00e9', 64); // 64 characters, 128 bytes of UTF-8
        foreach (var pw in new[] { tooLong, tooLongMultibyte })
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetEncryption(pw, OwnerPw));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("127", ex.Message);
            ex = Assert.Throws<PdfException>(() => doc.SetEncryption(UserPw, pw));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("127", ex.Message);
        }
        foreach (var bad in new[] { 256, 512, -1, int.MinValue, int.MaxValue })
        {
            var ex = Assert.Throws<PdfException>(() => doc.SetEncryption(UserPw, OwnerPw, (PdfPermissions)bad));
            Assert.Equal(-3, ex.Code);
            Assert.Contains("permissions", ex.Message);
        }
        AssertFirstSettingHolds(doc, files, UserPw, OwnerPw);

        // 127 bytes (63 two-byte characters and one more) is the longest password, in either place.
        var longest = new string('\u00e9', 63) + "a";
        doc.SetEncryption(longest, OwnerPw);
        AssertOpens(files.Pdf(doc.Render()), longest);
        doc.SetEncryption(UserPw, longest);
        AssertOpens(files.Pdf(doc.Render()), longest);
    }

    [Fact]
    public void PasswordWithANulOrAnUnpairedSurrogateIsRejectedBeforeTheNativeCall()
    {
        using var files = new Scratch();
        using var doc = DocumentWithFirstSetting();
        foreach (var bad in new[] { "ab\0cd", "\0", "ab\0", "\ud800", "a\udc00", "\udc00\ud800", "ab\ud83d" })
        {
            Assert.Equal("userPassword", Assert.Throws<ArgumentException>(() => doc.SetEncryption(bad, OwnerPw)).ParamName);
            Assert.Equal("ownerPassword", Assert.Throws<ArgumentException>(() => doc.SetEncryption(UserPw, bad)).ParamName);
        }
        // A call that had reached the native layer would have set "ab" (the C string cut at the NUL) or a password with
        // U+FFFD (the lone surrogate converted), and the first setting would be gone.
        AssertFirstSettingHolds(doc, files, "ab", "\ufffd", "a\ufffd", UserPw, OwnerPw);
    }

    [Fact]
    public void NonAsciiPasswordsOpenInQpdfAsUtf8()
    {
        using var files = new Scratch();
        var cases = new (string User, string Owner, string[] Wrong)[]
        {
            // Wrong: the letter without its accent, and a lossy '?'.
            ("caf\u00e9", "\u4e2d\u6587pw", new[] { "cafe", "caf?" }),
            // A character outside the BMP is a surrogate pair in a .NET string and four bytes of UTF-8.
            ("pw\U0001F600", "owner \u00fc", new[] { "pw?", "pw??", "pw\ufffd", "pw\ufffd\ufffd" }),
        };
        foreach (var (user, owner, wrong) in cases)
        {
            var path = files.Pdf(RenderEncrypted(user, owner, PdfPermissions.Print));
            AssertOpens(path, user);
            AssertOpens(path, owner);
            foreach (var pw in wrong) AssertRefuses(path, pw);
        }
    }

    [Fact]
    public void ClearEncryptionWritesTheSameBytesAsADocumentThatNeverEncrypted()
    {
        using var files = new Scratch();
        using var doc = SmallDocument();
        var plain = doc.Render();
        Assert.DoesNotContain("/Encrypt", Encoding.Latin1.GetString(plain));

        Assert.Same(doc, doc.ClearEncryption()); // nothing to clear
        Assert.Equal(plain, doc.Render());

        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print);
        Assert.Contains("/Encrypt", Encoding.Latin1.GetString(doc.Render()));

        Assert.Same(doc, doc.ClearEncryption());
        var off = doc.Render();
        Assert.Equal(plain, off);
        var path = files.Pdf(off);
        Assert.Contains("File is not encrypted", ShowEncryption(path, null).Output);
        AssertOpens(path, null);

        // And it can be switched on again.
        doc.SetEncryption(UserPw, OwnerPw);
        var again = files.Pdf(doc.Render());
        AssertRefuses(again, null);
        AssertOpens(again, UserPw);
    }

    [Fact]
    public void DecryptedFileHasTheSamePagesAndTextAsThePlainOne()
    {
        using var files = new Scratch();
        using var doc = SmallDocument();
        var plainBytes = doc.Render();
        doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print);
        var encryptedBytes = doc.Render();
        Assert.Contains("Secret title", Encoding.Latin1.GetString(plainBytes));
        Assert.DoesNotContain("Secret title", Encoding.Latin1.GetString(encryptedBytes));

        var plain = Qdf(files, files.Pdf(plainBytes), null);
        var encryptedPath = files.Pdf(encryptedBytes);
        Assert.Contains("Quarterly Report", plain);
        Assert.Contains("Page two.", plain);
        Assert.True(plain == Qdf(files, encryptedPath, UserPw), "decrypted with the user password it differs from the plain file");
        Assert.True(plain == Qdf(files, encryptedPath, OwnerPw), "decrypted with the owner password it differs from the plain file");
    }

    [Fact]
    public void PdfaDocumentRefusesToRenderEncryptedAndRendersAgainOnceCleared()
    {
        using var doc = PdfaDocument(out var font);
        doc.AddText("ABC", font, 12f);
        Assert.Same(doc, doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print)); // accepted; render refuses
        var ex = Assert.Throws<PdfException>(() => doc.Render());
        Assert.Equal(-4, ex.Code);
        Assert.Contains("PDF/A", ex.Message);

        doc.ClearEncryption();
        var text = Encoding.Latin1.GetString(doc.Render());
        Assert.Contains("pdfaid", text);
        Assert.DoesNotContain("/Encrypt", text);
    }

    [Fact]
    public void PdfUaDocumentEncryptsWithAnyPermissionsAndAlwaysGrantsAccessibility()
    {
        using var files = new Scratch();
        using var doc = PdfUaDocument(out var font);
        doc.AddText("ABC", font, 18f).HeadingLast(1);
        string path = "";
        foreach (var permissions in new[]
                 {
                     PdfPermissions.None, PdfPermissions.Print | PdfPermissions.Copy,
                     PdfPermissions.All & ~PdfPermissions.Accessibility, PdfPermissions.All,
                 })
        {
            doc.SetEncryption(UserPw, OwnerPw, permissions);
            path = files.Pdf(doc.Render());
            AssertOpens(path, UserPw);
            Assert.Equal("allowed", ShowEncryption(path, UserPw).Info["extract for accessibility"]);
        }
        Assert.Contains("/StructTreeRoot", Qdf(files, path, UserPw));
    }

    [Fact]
    public void EncryptionMethodsOnADisposedDocumentThrow()
    {
        var doc = new PdfDocument();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => doc.SetEncryption(UserPw, OwnerPw));
        Assert.Throws<ObjectDisposedException>(() => doc.SetEncryption(UserPw, OwnerPw, PdfPermissions.Print));
        Assert.Throws<ObjectDisposedException>(() => doc.ClearEncryption());
    }
}
