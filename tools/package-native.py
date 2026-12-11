#!/usr/bin/env python3
"""Packages the built C ABI library (`cargo build --release --locked -p ffi`) as a release archive.

    python3 tools/package-native.py [--target TRIPLE] [--lib FILE] [--out DIR] [--version X.Y.Z] [--root DIR]

Writes `pdfgen-ffi-<version>-<target>.tar.gz` (`.zip` for Windows) to DIR (default `dist`) and prints its path, size,
SHA-256 and members. The archive has one top-level directory of the same name:

    README.txt                  one line naming the version and target, then where the sources are
    LICENSE-APACHE, LICENSE-MIT
    include/pdfgen.h            the C header (ffi/include/pdfgen.h)
    lib/<library>               libpdfgen_ffi.so, libpdfgen_ffi.dylib or pdfgen_ffi.dll
    lib/pdfgen_ffi.dll.lib      Windows only: the import library a C or C++ program links against

TARGET is one of the four release targets (default: the host's, from `rustc -vV`). The library is read from
CARGO_TARGET_DIR (default `target`) under `release/` unless --lib says otherwise, and its file header must match
TARGET (ELF machine, Mach-O CPU type or PE machine), so a runner that is not the architecture its label says cannot
ship a library under the wrong name. VERSION defaults to the workspace version in Cargo.toml.

For the Windows target the import library is the file `cargo build` writes next to the DLL, `pdfgen_ffi.dll.lib`
(rustc names it `<dll>.lib`). It is required: a missing or unreadable one is an error, and so is one that does not
start like a COFF import library, which is an `ar` archive (`!<arch>` magic, then a first member header).

The archive is reproducible from the same inputs: members are sorted, owned by uid 0 with no names, carry fixed modes
and the time SOURCE_DATE_EPOCH gives (1980-01-01, the earliest a zip stores, when it is unset), and the gzip header
has no name or time. The names inside are relative; no path of the build machine appears. Standard library only;
works on Python 3.10.
"""
import argparse
import gzip
import hashlib
import importlib.util
import io
import os
import re
import struct
import subprocess
import sys
import tarfile
import time
import zipfile
from pathlib import Path
from typing import Callable, NamedTuple

REPO = "patcsy88/pdfgen"
DEFAULT_EPOCH = 315532800  # 1980-01-01T00:00:00Z


class PackageError(Exception):
    pass


def check_elf(head, machine):
    if head[:4] != b"\x7fELF":
        return "not an ELF file"
    if len(head) < 20 or head[4] != 2 or head[5] != 1:
        return "not a 64-bit little-endian ELF file"
    kind, found = struct.unpack_from("<HH", head, 16)
    if kind != 3:
        return "not an ELF shared object"
    if found != machine:
        return f"ELF machine 0x{found:x}, expected 0x{machine:x}"
    return None


def check_macho(head, cpu):
    if head[:4] != b"\xcf\xfa\xed\xfe":
        return "not a thin 64-bit little-endian Mach-O file"
    found, _, kind = struct.unpack_from("<III", head, 4)
    if kind != 6:
        return "not a Mach-O dynamic library"
    if found != cpu:
        return f"Mach-O CPU type 0x{found:x}, expected 0x{cpu:x}"
    return None


def check_pe(head, machine):
    if head[:2] != b"MZ" or len(head) < 0x40:
        return "not a PE file"
    (offset,) = struct.unpack_from("<I", head, 0x3C)
    if offset + 24 > len(head) or head[offset:offset + 4] != b"PE\0\0":
        return "not a PE file"
    found = struct.unpack_from("<H", head, offset + 4)[0]
    flags = struct.unpack_from("<H", head, offset + 22)[0]
    if not flags & 0x2000:
        return "not a PE DLL"
    if found != machine:
        return f"PE machine 0x{found:x}, expected 0x{machine:x}"
    return None


def check_import_library(head):
    """A COFF import library is an `ar` archive: 8 bytes of magic, then 60-byte member headers ending in "`\\n"."""
    if head[:8] != b"!<arch>\n":
        return "not an archive (no `!<arch>` magic)"
    if head[66:68] != b"`\n":
        return "the first archive member header is truncated or malformed"
    return None


class Target(NamedTuple):
    library: str  # file name of the shared library
    ext: str  # archive extension
    check: Callable  # (file head, machine) -> problem text or None
    machine: int
    implib: bool  # an import library, `<library>.lib`, is built next to the library and shipped with it


TARGETS = {
    "x86_64-unknown-linux-gnu": Target("libpdfgen_ffi.so", "tar.gz", check_elf, 0x3E, False),
    "aarch64-unknown-linux-gnu": Target("libpdfgen_ffi.so", "tar.gz", check_elf, 0xB7, False),
    "aarch64-apple-darwin": Target("libpdfgen_ffi.dylib", "tar.gz", check_macho, 0x0100000C, False),
    "x86_64-pc-windows-msvc": Target("pdfgen_ffi.dll", "zip", check_pe, 0x8664, True),
}


def host_triple():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    m = re.search(r"^host: (\S+)$", out, re.M)
    if not m:
        raise PackageError("`rustc -vV` printed no host line")
    return m.group(1)


def workspace_version(root):
    """The workspace version, read by tools/version-check.py so there is one parser for it."""
    spec = importlib.util.spec_from_file_location("version_check", Path(__file__).resolve().with_name("version-check.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.cargo_toml(root)


def source_date_epoch(env):
    value = env.get("SOURCE_DATE_EPOCH")
    if value is None or value == "":
        return DEFAULT_EPOCH
    if not re.fullmatch(r"\d+", value):
        raise PackageError(f"SOURCE_DATE_EPOCH={value!r} is not a number of seconds")
    return max(int(value), DEFAULT_EPOCH)


def readme_text(version, target, library, implib):
    link = (
        f"To link it from C or C++ with MSVC, pass lib/{library}.lib (the import library) to the linker;\n"
        "the DLL has to be on PATH when the program runs.\n"
        if implib
        else ""
    )
    return (
        f"pdfgen-ffi {version} ({target})\n"
        "\n"
        f"The pdfgen C ABI as a shared library: lib/{library}, declared in include/pdfgen.h.\n"
        f"{link}"
        f"Source, README and the .NET, Node.js, Python, Java and Go wrappers: https://github.com/{REPO}/tree/v{version}\n"
        "Licensed under MIT OR Apache-2.0: see LICENSE-MIT and LICENSE-APACHE.\n"
        f"Verify this download: gh attestation verify <this file> --repo {REPO}\n"
    ).encode("utf-8")


def read_library(path, target):
    t = TARGETS[target]
    if path.name != t.library:
        raise PackageError(f"{path}: expected a file named {t.library} for {target}")
    try:
        data = path.read_bytes()
    except OSError as e:
        raise PackageError(f"cannot read the library: {e}")
    problem = t.check(data[:65536], t.machine)
    if problem:
        raise PackageError(f"{path} is not a library for {target}: {problem}")
    return data


def import_library_path(lib_path):
    """Where rustc writes the import library of a DLL: the DLL's file name plus `.lib`."""
    return lib_path.with_name(lib_path.name + ".lib")


def read_import_library(lib_path):
    path = import_library_path(lib_path)
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        raise PackageError(f"{path}: the import library is missing; `cargo build --release -p ffi` writes it next to the DLL")
    except OSError as e:
        raise PackageError(f"cannot read the import library: {e}")
    problem = check_import_library(data[:68])
    if problem:
        raise PackageError(f"{path} is not an import library: {problem}")
    return data


def text_file(path):
    """A text file as git stores it: a Windows checkout may have turned its LF into CRLF."""
    return path.read_bytes().replace(b"\r\n", b"\n")


def members(root, target, version, lib_data, implib_data):
    """(name, bytes, mode) for every file, sorted by name, under the archive's top-level directory."""
    library = TARGETS[target].library
    top = f"pdfgen-ffi-{version}-{target}"
    files = [
        ("README.txt", readme_text(version, target, library, implib_data is not None), 0o644),
        ("LICENSE-APACHE", text_file(root / "LICENSE-APACHE"), 0o644),
        ("LICENSE-MIT", text_file(root / "LICENSE-MIT"), 0o644),
        ("include/pdfgen.h", text_file(root / "ffi" / "include" / "pdfgen.h"), 0o644),
        (f"lib/{library}", lib_data, 0o755),
    ]
    if implib_data is not None:
        files.append((f"lib/{library}.lib", implib_data, 0o644))
    return [(f"{top}/{name}", data, mode) for name, data, mode in sorted(files)]


def write_tar_gz(path, files, epoch):
    with open(path, "wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tar:
                for name, data, mode in files:
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    info.mode = mode
                    info.mtime = epoch
                    info.uid = info.gid = 0
                    info.uname = info.gname = ""
                    tar.addfile(info, io.BytesIO(data))


def write_zip(path, files, epoch):
    stamp = time.gmtime(epoch)[:6]
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for name, data, mode in files:
            info = zipfile.ZipInfo(name, stamp)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3  # Unix whatever the host, so the bytes do not depend on it
            info.external_attr = (0o100000 | mode) << 16
            zf.writestr(info, data, compresslevel=9)


def package(root, target, lib_path, out_dir, version, epoch):
    """Writes the archive for `target` into `out_dir` and returns its path."""
    if target not in TARGETS:
        raise PackageError(f"unknown target {target!r}; one of {', '.join(sorted(TARGETS))}")
    lib_data = read_library(lib_path, target)
    implib_data = read_import_library(lib_path) if TARGETS[target].implib else None
    files = members(root, target, version, lib_data, implib_data)
    out_dir.mkdir(parents=True, exist_ok=True)
    final = out_dir / f"pdfgen-ffi-{version}-{target}.{TARGETS[target].ext}"
    part = final.with_name(final.name + ".part")
    try:
        (write_zip if final.suffix == ".zip" else write_tar_gz)(part, files, epoch)
        os.replace(part, final)
    finally:
        part.unlink(missing_ok=True)
    return final


def list_archive(path):
    """(mode, size, name) of every member, read back from the file."""
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as zf:
            return [((i.external_attr >> 16) & 0o777, i.file_size, i.filename) for i in zf.infolist()]
    with tarfile.open(path, "r:gz") as tar:
        return [(m.mode & 0o777, m.size, m.name) for m in tar.getmembers()]


def main(argv):
    ap = argparse.ArgumentParser(description="Package the built pdfgen C ABI library for a release.")
    ap.add_argument("--target", help="Rust target triple (default: the host's)")
    ap.add_argument("--lib", type=Path, help="the built library (default: CARGO_TARGET_DIR or target, then release/)")
    ap.add_argument("--out", type=Path, default=Path("dist"), help="directory for the archive (default: dist)")
    ap.add_argument("--version", help="release version (default: the workspace version)")
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent, help="repository root")
    args = ap.parse_args(argv)
    root = args.root.resolve()
    try:
        target = args.target or host_triple()
        if target not in TARGETS:
            raise PackageError(f"unknown target {target!r}; one of {', '.join(sorted(TARGETS))}")
        version = args.version or workspace_version(root)
        lib = args.lib or Path(os.environ.get("CARGO_TARGET_DIR") or root / "target") / "release" / TARGETS[target].library
        archive = package(root, target, lib, args.out, version, source_date_epoch(os.environ))
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        print(f"{archive}  {archive.stat().st_size} bytes  sha256 {digest}")
        for mode, size, name in list_archive(archive):
            print(f"  {mode:04o} {size:>9} {name}")
    except (PackageError, OSError, subprocess.CalledProcessError, ValueError) as e:
        print(f"package-native: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
