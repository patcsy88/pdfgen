#!/usr/bin/env python3
"""Downloads the pinned qpdf release for this machine, checks its SHA-256, unpacks it, and prints the bin directory.

The wrapper and C ABI tests run `qpdf --check` on every PDF they write. Linux gets qpdf from apt, but the
Windows and macOS runners have none, and arm64 runners differ in what they carry, so those jobs install the same
upstream binary build everywhere: https://github.com/qpdf/qpdf/releases (Apache-2.0; a test tool, never shipped).

    python tools/install-qpdf.py --dest "$RUNNER_TEMP/qpdf" >> "$GITHUB_PATH"

To move to a new release, change VERSION and every digest below. A digest is the SHA-256 of the asset as
`gh api repos/qpdf/qpdf/releases/latest --jq '.assets[] | "\\(.name) \\(.digest)"'` lists it; compare it with a
download of your own before trusting it. The script verifies the digest before it unpacks anything, refuses a
member that would land outside the destination, and restores the executable bits and the symbolic links that the
Linux and macOS archives rely on (`zipfile.extractall` writes a link as a short text file).
"""

import argparse
import hashlib
import os
import platform
import stat
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

VERSION = "12.4.3"
URL = "https://github.com/qpdf/qpdf/releases/download/v{version}/{asset}"

# (system, machine, lower case) -> (asset, sha256)
ASSETS = {
    ("linux", "x86_64"): (f"qpdf-{VERSION}-bin-linux-x86_64.zip", "03de273657212297dd27d1c7d827e30b181a96dac7f0ce8466f20b38455c1781"),
    ("linux", "aarch64"): (f"qpdf-{VERSION}-bin-linux-aarch64.zip", "6141a6ab3e94f48de878748981c3a14601f56d504fca972fea642dc17595d67d"),
    ("darwin", "x86_64"): (f"qpdf-{VERSION}-bin-macos-x86_64.zip", "0cb25c87144b084f4b964c032490c89d4af174cd6fde58204194250726f29778"),
    ("darwin", "arm64"): (f"qpdf-{VERSION}-bin-macos-arm64.zip", "037bd95c5ebce1fea87ee4da7e4c03a0fa1dd3aba048965e0fd666280154f7bb"),
    ("windows", "amd64"): (f"qpdf-{VERSION}-msvc64.zip", "ca71e0cf021ba87613d791ac4c5ce735c10b6e21aee3ed1dae40a87f48cb7e30"),
    ("windows", "arm64"): (f"qpdf-{VERSION}-msvc-arm64.zip", "b3dbb3a1e478b3cecdb9d0b35fefc5477e06eb3aeeede91443998c6885dc39b6"),
}
SHA256 = {asset: digest for asset, digest in ASSETS.values()}


def fail(message):
    print(f"install-qpdf: {message}", file=sys.stderr)
    sys.exit(1)


def host_asset():
    key = (platform.system().lower(), platform.machine().lower())
    if key not in ASSETS:
        fail(f"no pinned qpdf build for {key[0]} on {key[1]}; known: {sorted(ASSETS)}")
    return ASSETS[key][0]


def download(asset, target):
    url = URL.format(version=VERSION, asset=asset)
    if not url.startswith("https://"):
        fail(f"refusing a non-https url: {url}")
    request = urllib.request.Request(url, headers={"User-Agent": "pdfgen-ci"})
    last = None
    for _ in range(3):
        try:
            with urllib.request.urlopen(request, timeout=120) as response, open(target, "wb") as out:
                while chunk := response.read(1 << 20):
                    out.write(chunk)
            return
        except OSError as e:  # URLError and timeouts are OSError
            last = e
    fail(f"cannot download {url}: {last}")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def inside(root, candidate):
    return os.path.commonpath([root, candidate]) == str(root)


def unpack(archive, dest):
    """Unpacks `archive` under `dest`; returns the directory that holds the qpdf executable."""
    dest = dest.resolve()
    with zipfile.ZipFile(archive) as z:
        for info in z.infolist():
            target = (dest / info.filename).resolve()
            if not inside(dest, target):
                fail(f"{info.filename} would be written outside {dest}")
            mode = info.external_attr >> 16
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            if stat.S_ISLNK(mode):
                link = z.read(info).decode()
                if not inside(dest, (target.parent / link).resolve()):
                    fail(f"{info.filename} links to {link}, outside {dest}")
                if target.is_symlink() or target.exists():
                    target.unlink()
                os.symlink(link, target)
                continue
            target.write_bytes(z.read(info))
            if mode & 0o111:
                target.chmod(target.stat().st_mode | 0o111)
    found = sorted(p for name in ("qpdf", "qpdf.exe") for p in dest.rglob(name) if p.is_file() and p.parent.name == "bin")
    if len(found) != 1:
        fail(f"expected one qpdf executable in a bin directory under {dest}, found {[str(p) for p in found]}")
    return found[0].parent


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--dest", required=True, type=Path, help="directory to unpack into")
    ap.add_argument("--asset", help="a pinned asset name instead of the one for this machine (to test a download)")
    args = ap.parse_args(argv)

    asset = args.asset or host_asset()
    if asset not in SHA256:
        fail(f"{asset} is not pinned; known: {sorted(SHA256)}")
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp) / asset
        download(asset, archive)
        actual = sha256(archive)
        if actual != SHA256[asset]:
            fail(f"{asset}: sha256 is {actual}, pinned {SHA256[asset]}")
        args.dest.mkdir(parents=True, exist_ok=True)
        bin_dir = unpack(archive, args.dest)
    print(bin_dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
