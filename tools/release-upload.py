#!/usr/bin/env python3
"""Attaches files to the GitHub release of a tag without ever replacing an asset.

    python3 tools/release-upload.py --repo OWNER/REPO --tag vX.Y.Z FILE [FILE ...]

- No release has the tag: a DRAFT release is created (no notes; the maintainer writes them and publishes it), then
  every file is uploaded.
- A release has the tag, draft or published: only the files whose names are not among its assets are uploaded. A file
  that is already there is left alone, even when its bytes differ (a warning says so): an asset is never deleted or
  overwritten, and nothing here passes `--clobber`.

Needs `gh` on PATH and GH_TOKEN with `contents: write`. Standard library only.
"""
import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

# One line of JSON per release; `digest` is null for assets uploaded before GitHub recorded one.
RELEASES_JQ = ".[] | {tag: .tag_name, draft: .draft, assets: [.assets[] | {name: .name, digest: .digest}]}"


class ReleaseError(Exception):
    pass


def run_gh(args):
    try:
        p = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8")
    except OSError as e:
        raise ReleaseError(f"cannot run gh: {e}")
    if p.returncode != 0:
        raise ReleaseError(f"`gh {' '.join(args[:2])}` failed:\n{p.stderr.strip()}")
    return p.stdout


def json_values(text):
    """Every JSON value in `text`, one after another (compact lines or pretty-printed)."""
    decoder = json.JSONDecoder()
    pos = 0
    while True:
        while pos < len(text) and text[pos].isspace():
            pos += 1
        if pos >= len(text):
            return
        value, pos = decoder.raw_decode(text, pos)
        yield value


def find_release(gh, repo, tag):
    """The release for `tag`, drafts included (listing needs push access, which the token has), or None."""
    out = gh(["api", "--paginate", f"repos/{repo}/releases?per_page=100", "--jq", RELEASES_JQ])
    for release in json_values(out):
        if release["tag"] == tag:
            return release
    return None


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def upload(gh, repo, tag, files, log=print):
    """Creates the draft if needed and uploads the files that are missing. Returns (uploaded, skipped) names."""
    names = [f.name for f in files]
    if len(set(names)) != len(names):
        raise ReleaseError("two files have the same name")
    release = find_release(gh, repo, tag)
    if release is None:
        version = tag[1:] if tag.startswith("v") else tag
        gh(["release", "create", tag, "--repo", repo, "--draft", "--verify-tag", "--title", f"pdfgen {version}", "--notes", ""])
        log(f"created draft release {tag}")
        release = {"tag": tag, "draft": True, "assets": []}
    else:
        log(f"release {tag} exists ({'draft' if release['draft'] else 'published'}) with {len(release['assets'])} assets")
    present = {a["name"]: a["digest"] for a in release["assets"]}
    uploaded, skipped = [], []
    for f in files:
        if f.name in present:
            remote = present[f.name]
            if remote and remote != f"sha256:{sha256(f)}":
                log(f"::warning::{f.name} is already on the release with different content ({remote}); left unchanged")
            else:
                log(f"skip {f.name}: already on the release")
            skipped.append(f.name)
            continue
        gh(["release", "upload", tag, str(f), "--repo", repo])
        log(f"uploaded {f.name}")
        uploaded.append(f.name)
    return uploaded, skipped


def main(argv):
    ap = argparse.ArgumentParser(description="Upload release assets that are not on the release yet; never overwrite.")
    ap.add_argument("--repo", required=True, help="OWNER/REPO")
    ap.add_argument("--tag", required=True, help="the release tag, e.g. v0.8.3")
    ap.add_argument("files", nargs="+", type=Path)
    args = ap.parse_args(argv)
    try:
        for f in args.files:
            if not f.is_file():
                raise ReleaseError(f"{f}: not a file")
        upload(run_gh, args.repo, args.tag, args.files)
    except ReleaseError as e:
        print(f"release-upload: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
