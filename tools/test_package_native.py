"""Tests for tools/package-native.py. Run: python3 -m unittest discover -s tools"""
import contextlib
import importlib.util
import io
import itertools
import os
import struct
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

TOOLS = Path(__file__).resolve().parent

spec = importlib.util.spec_from_file_location("package_native", TOOLS / "package-native.py")
pn = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pn)

VERSION = "1.2.3"
EPOCH = 1700000000


def fake_elf(machine):
    return b"\x7fELF" + bytes([2, 1, 1]) + bytes(9) + struct.pack("<HH", 3, machine) + b"elf payload"


def fake_macho(cpu):
    return b"\xcf\xfa\xed\xfe" + struct.pack("<III", cpu, 0, 6) + b"macho payload"


def fake_pe(machine):
    head = bytearray(0x40)
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 0x80)
    head += bytes(0x80 - len(head))
    return bytes(head) + b"PE\0\0" + struct.pack("<H", machine) + bytes(16) + struct.pack("<H", 0x2000) + b"pe payload"


def fake_implib(payload=b"import payload"):
    """An `ar` archive: the magic and one member whose 60-byte header is name, date, uid, gid, mode, size, "`\\n"."""
    header = b"/".ljust(16) + b"0".ljust(12) + b"0".ljust(6) + b"0".ljust(6) + b"0".ljust(8) + str(len(payload)).encode().ljust(10) + b"`\n"
    return b"!<arch>\n" + header + payload


IMPLIB = fake_implib()

LIBS = {
    "x86_64-unknown-linux-gnu": fake_elf(0x3E),
    "aarch64-unknown-linux-gnu": fake_elf(0xB7),
    "aarch64-apple-darwin": fake_macho(0x0100000C),
    "x86_64-pc-windows-msvc": fake_pe(0x8664),
}


class Packaging(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.root = self.tmp / "repo"
        (self.root / "ffi" / "include").mkdir(parents=True)
        (self.root / "LICENSE-MIT").write_bytes(b"MIT text\n")
        (self.root / "LICENSE-APACHE").write_bytes(b"Apache text\n")
        (self.root / "ffi" / "include" / "pdfgen.h").write_bytes(b"/* header */\n")

    def lib(self, target, data=None, implib=True):
        """The fake build output for `target`. A Windows target also gets `<dll>.lib`: `implib` is its bytes, or False for none."""
        path = self.tmp / "build" / target / pn.TARGETS[target].library
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(LIBS[target] if data is None else data)
        if pn.TARGETS[target].implib and implib is not False:
            pn.import_library_path(path).write_bytes(IMPLIB if implib is True else implib)
        return path

    def package(self, target, out="out", epoch=EPOCH, lib=None):
        return pn.package(self.root, target, lib or self.lib(target), self.tmp / out, VERSION, epoch)

    def test_tar_gz_layout_and_contents(self):
        target = "x86_64-unknown-linux-gnu"
        path = self.package(target)
        top = f"pdfgen-ffi-{VERSION}-{target}"
        self.assertEqual(path.name, f"{top}.tar.gz")
        with tarfile.open(path, "r:gz") as tar:
            members = tar.getmembers()
            self.assertEqual(
                [m.name for m in members],
                [f"{top}/{n}" for n in ("LICENSE-APACHE", "LICENSE-MIT", "README.txt", "include/pdfgen.h", "lib/libpdfgen_ffi.so")],
            )
            for m in members:
                self.assertTrue(m.isreg())
                self.assertFalse(os.path.isabs(m.name) or ".." in Path(m.name).parts, m.name)
                self.assertEqual((m.uid, m.gid, m.uname, m.gname, m.mtime), (0, 0, "", "", EPOCH), m.name)
                self.assertEqual(m.mode, 0o755 if m.name.endswith(".so") else 0o644, m.name)
            body = {m.name.split("/", 1)[1]: tar.extractfile(m).read() for m in members}
        self.assertEqual(body["lib/libpdfgen_ffi.so"], LIBS[target])
        self.assertEqual(body["include/pdfgen.h"], b"/* header */\n")
        self.assertEqual((body["LICENSE-MIT"], body["LICENSE-APACHE"]), (b"MIT text\n", b"Apache text\n"))
        self.assertEqual(body["README.txt"].decode().splitlines()[0], f"pdfgen-ffi {VERSION} ({target})")

    def test_windows_target_is_a_zip_with_the_dll_and_its_import_library(self):
        target = "x86_64-pc-windows-msvc"
        path = self.package(target)
        top = f"pdfgen-ffi-{VERSION}-{target}"
        self.assertEqual(path.name, f"{top}.zip")
        with zipfile.ZipFile(path) as zf:
            self.assertIsNone(zf.testzip())
            self.assertEqual(
                zf.namelist(),
                [f"{top}/{n}" for n in ("LICENSE-APACHE", "LICENSE-MIT", "README.txt", "include/pdfgen.h", "lib/pdfgen_ffi.dll", "lib/pdfgen_ffi.dll.lib")],
            )
            self.assertEqual(zf.read(f"{top}/lib/pdfgen_ffi.dll"), LIBS[target])
            self.assertEqual(zf.read(f"{top}/lib/pdfgen_ffi.dll.lib"), IMPLIB)
            readme = zf.read(f"{top}/README.txt").decode()
            self.assertEqual(readme.splitlines()[0], f"pdfgen-ffi {VERSION} ({target})")
            self.assertIn("lib/pdfgen_ffi.dll.lib (the import library)", readme)
            for info in zf.infolist():
                self.assertEqual(info.date_time, (2023, 11, 14, 22, 13, 20), info.filename)
                self.assertEqual(info.create_system, 3)
                self.assertEqual((info.external_attr >> 16) & 0o777, 0o755 if info.filename.endswith(".dll") else 0o644, info.filename)

    def test_only_the_windows_archive_carries_an_import_library(self):
        for target in pn.TARGETS:
            with self.subTest(target=target):
                lib = self.lib(target)
                (lib.parent / (lib.name + ".lib")).write_bytes(IMPLIB)  # a stray one next to a .so or .dylib must stay out
                names = [name for _, _, name in pn.list_archive(self.package(target, out=f"out-{target}", lib=lib))]
                self.assertEqual(any(n.endswith(".lib") for n in names), target.endswith("windows-msvc"), names)

    def test_a_missing_import_library_is_refused_and_leaves_no_archive(self):
        target = "x86_64-pc-windows-msvc"
        with self.assertRaisesRegex(pn.PackageError, r"pdfgen_ffi\.dll\.lib: the import library is missing"):
            self.package(target, lib=self.lib(target, implib=False))
        self.assertFalse((self.tmp / "out").exists())

    def test_an_import_library_that_is_not_an_archive_is_refused(self):
        target = "x86_64-pc-windows-msvc"
        cases = [
            (b"", "no `!<arch>` magic"),
            (b"MZ" + bytes(100), "no `!<arch>` magic"),  # the DLL copied over its own import library
            (IMPLIB[:40], "truncated or malformed"),  # a build that was cut off after the magic and part of one header
            (b"!<arch>\n" + bytes(60), "truncated or malformed"),  # the magic, then a header without its "`\n" terminator
        ]
        for data, message in cases:
            with self.subTest(message=message, size=len(data)):
                with self.assertRaisesRegex(pn.PackageError, message):
                    self.package(target, lib=self.lib(target, implib=data))
        self.assertFalse((self.tmp / "out").exists())

    def test_every_release_target_packages_its_own_library(self):
        for target, data in LIBS.items():
            with self.subTest(target=target):
                path = self.package(target, out=f"out-{target}")
                names = [name for _, _, name in pn.list_archive(path)]
                self.assertIn(f"pdfgen-ffi-{VERSION}-{target}/lib/{pn.TARGETS[target].library}", names)

    def test_archives_are_byte_identical_whatever_the_source_times_and_the_clock(self):
        # The clock jumps 7 s per reading, so a gzip header (or anything else) that took the current time would differ.
        ticks = itertools.count(1700000000, 7)
        for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
            with self.subTest(target=target), mock.patch("time.time", lambda: next(ticks)):
                first = self.package(target, out="a")
                lib = self.lib(target)
                files = [self.root / "LICENSE-MIT", self.root / "ffi" / "include" / "pdfgen.h", lib]
                if pn.TARGETS[target].implib:
                    files.append(pn.import_library_path(lib))
                for f in files:
                    os.utime(f, (1000000000, 1000000000))
                second = self.package(target, out="b")
                self.assertEqual(first.read_bytes(), second.read_bytes())

    def test_a_crlf_checkout_packages_the_same_bytes_as_an_lf_one(self):
        target = "x86_64-pc-windows-msvc"
        lf = self.package(target, out="lf")
        (self.root / "LICENSE-MIT").write_bytes(b"MIT text\r\n")
        (self.root / "LICENSE-APACHE").write_bytes(b"Apache text\r\n")
        (self.root / "ffi" / "include" / "pdfgen.h").write_bytes(b"/* header */\r\n")
        crlf = self.package(target, out="crlf")
        self.assertEqual(lf.read_bytes(), crlf.read_bytes())

    def test_a_different_epoch_gives_a_different_archive_and_the_default_is_1980(self):
        target = "aarch64-apple-darwin"
        self.assertNotEqual(self.package(target, out="a", epoch=EPOCH).read_bytes(), self.package(target, out="b", epoch=EPOCH + 1).read_bytes())
        self.assertEqual(pn.source_date_epoch({}), 315532800)
        self.assertEqual(pn.source_date_epoch({"SOURCE_DATE_EPOCH": "0"}), 315532800)  # a zip cannot store earlier
        self.assertEqual(pn.source_date_epoch({"SOURCE_DATE_EPOCH": str(EPOCH)}), EPOCH)
        with self.assertRaises(pn.PackageError):
            pn.source_date_epoch({"SOURCE_DATE_EPOCH": "now"})

    def test_a_library_for_the_wrong_architecture_is_refused(self):
        cases = [
            ("aarch64-unknown-linux-gnu", fake_elf(0x3E), "ELF machine 0x3e"),  # an x86-64 .so from a runner that is not arm64
            ("x86_64-unknown-linux-gnu", fake_elf(0xB7), "ELF machine 0xb7"),
            ("aarch64-apple-darwin", fake_macho(0x01000007), "Mach-O CPU type 0x1000007"),  # an Intel dylib
            ("x86_64-pc-windows-msvc", fake_pe(0xAA64), "PE machine 0xaa64"),  # an arm64 dll
            ("x86_64-pc-windows-msvc", fake_elf(0x3E), "not a PE file"),
            ("aarch64-apple-darwin", b"\xca\xfe\xba\xbe" + bytes(32), "thin 64-bit"),  # a universal binary
            ("x86_64-unknown-linux-gnu", b"", "not an ELF file"),
        ]
        for target, data, message in cases:
            with self.subTest(target=target, message=message):
                with self.assertRaisesRegex(pn.PackageError, message):
                    self.package(target, lib=self.lib(target, data))
        self.assertFalse((self.tmp / "out").exists(), "a refused library must leave no archive behind")

    def test_a_library_that_is_not_a_dll_or_shared_object_is_refused(self):
        exe = bytearray(fake_elf(0x3E))
        struct.pack_into("<H", exe, 16, 2)  # ET_EXEC
        with self.assertRaisesRegex(pn.PackageError, "not an ELF shared object"):
            self.package("x86_64-unknown-linux-gnu", lib=self.lib("x86_64-unknown-linux-gnu", bytes(exe)))
        pe = bytearray(fake_pe(0x8664))
        struct.pack_into("<H", pe, 0x80 + 22, 0x0002)  # an executable image, not a DLL
        with self.assertRaisesRegex(pn.PackageError, "not a PE DLL"):
            self.package("x86_64-pc-windows-msvc", lib=self.lib("x86_64-pc-windows-msvc", bytes(pe)))

    def test_a_library_with_the_wrong_file_name_is_refused(self):
        wrong = self.tmp / "libother.so"
        wrong.write_bytes(LIBS["x86_64-unknown-linux-gnu"])
        with self.assertRaisesRegex(pn.PackageError, "libpdfgen_ffi.so"):
            self.package("x86_64-unknown-linux-gnu", lib=wrong)

    def test_an_unknown_target_is_refused(self):
        with self.assertRaisesRegex(pn.PackageError, "unknown target"):
            pn.package(self.root, "riscv64gc-unknown-linux-gnu", self.tmp / "x", self.tmp / "out", VERSION, EPOCH)

    def test_main_writes_the_archive_and_lists_what_is_in_it(self):
        target = "x86_64-unknown-linux-gnu"
        lib = self.lib(target)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = pn.main(["--root", str(self.root), "--target", target, "--lib", str(lib), "--out", str(self.tmp / "dist"), "--version", VERSION])
        self.assertEqual(code, 0)
        archive = self.tmp / "dist" / f"pdfgen-ffi-{VERSION}-{target}.tar.gz"
        self.assertTrue(archive.is_file())
        self.assertEqual(sorted(p.name for p in (self.tmp / "dist").iterdir()), [archive.name], "no .part file left behind")
        self.assertIn(f"{target}/lib/libpdfgen_ffi.so", out.getvalue())

    def test_main_exits_1_when_the_windows_import_library_is_missing(self):
        target = "x86_64-pc-windows-msvc"
        lib = self.lib(target, implib=False)
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            code = pn.main(["--root", str(self.root), "--target", target, "--lib", str(lib), "--out", str(self.tmp / "dist"), "--version", VERSION])
        self.assertEqual(code, 1)
        self.assertIn("the import library is missing", err.getvalue())

    def test_main_finds_the_import_library_next_to_the_dll_in_cargo_target_dir(self):
        target = "x86_64-pc-windows-msvc"
        lib = self.lib(target)
        release = lib.parent.parent / "release"  # CARGO_TARGET_DIR/release/, where cargo writes both files
        release.mkdir()
        for f in (lib, pn.import_library_path(lib)):
            f.rename(release / f.name)
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": str(lib.parent.parent)}), contextlib.redirect_stdout(out):
            code = pn.main(["--root", str(self.root), "--target", target, "--out", str(self.tmp / "dist"), "--version", VERSION])
        self.assertEqual(code, 0)
        self.assertIn("lib/pdfgen_ffi.dll.lib", out.getvalue())

    def test_main_exits_1_with_a_message_for_a_wrong_library(self):
        target = "aarch64-unknown-linux-gnu"
        lib = self.lib(target, fake_elf(0x3E))
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            code = pn.main(["--root", str(self.root), "--target", target, "--lib", str(lib), "--out", str(self.tmp / "dist"), "--version", VERSION])
        self.assertEqual(code, 1)
        self.assertIn("is not a library for aarch64-unknown-linux-gnu: ELF machine 0x3e", err.getvalue())


if __name__ == "__main__":
    unittest.main()
