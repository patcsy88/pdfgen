#!/usr/bin/env python3
"""Writes a CycloneDX 1.5 SBOM (JSON) for the Rust workspace.

    python3 tools/sbom.py [--root DIR] [--output FILE]      (default output: stdout)

Every package in Cargo.lock becomes one component: name, version, purl, SPDX license expression and, for crates.io
packages, the SHA-256 that Cargo.lock records for the .crate file. The licence comes from `cargo metadata --locked`,
which also gives the dependency graph. `ffi` (the crate built into the shipped libpdfgen_ffi) is the BOM's subject
(`metadata.component`); the other workspace crate, `pdfgen-core`, is a component without a hash, because no
.crate file exists for it. Workspace crates get `pkg:generic/` purls: they are not on crates.io, and a `pkg:cargo/ffi`
purl would name an unrelated crate there.

`scope` says whether the shipped library can contain a crate: `required` when `ffi` reaches it through normal or
build dependencies on some platform, `excluded` when only a dev-dependency does (the test-only crates). The BOM covers
every platform at once, so a given build contains a subset of the `required` crates.

The output is deterministic. `serialNumber` is a UUIDv5 of the document, and `metadata.timestamp` is present only when
SOURCE_DATE_EPOCH is set (the release workflow sets it to the tag commit's time).

The workspace must be locked: it runs `cargo metadata --locked`, which fails when Cargo.lock needs an update, and it
refuses a package that does not come from crates.io (deny.toml allows no other source). Standard library only; works
on Python 3.10.
"""
import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import uuid
from pathlib import Path
from urllib.parse import quote

ROOT_PACKAGE = "ffi"
# Cargo.lock names crates.io this way; `sparse+` is how cargo metadata may spell the sparse index.
CRATES_IO = ("registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/")
SCHEMA = "http://cyclonedx.org/schema/bom-1.5.schema.json"


class SbomError(Exception):
    pass


def parse_cargo_lock(text):
    """The `[[package]]` tables of a version 3 or 4 Cargo.lock, as dicts with name, version, source and checksum."""
    m = re.search(r"^version = (\d+)$", text, re.M)
    if not m or m.group(1) not in ("3", "4"):
        raise SbomError(f"Cargo.lock: unsupported lock file version {m.group(1) if m else 'missing'} (need 3 or 4)")
    packages = []
    current = None
    for line in text.splitlines():
        if line == "[[package]]":
            current = {"name": None, "version": None, "source": None, "checksum": None}
            packages.append(current)
        elif line.startswith("["):
            current = None  # [metadata], [[patch.unused]]: not locked packages
        elif current is not None:
            kv = re.fullmatch(r'(name|version|source|checksum) = "([^"]*)"', line)
            if kv:
                current[kv.group(1)] = kv.group(2)
    for p in packages:
        if p["name"] is None or p["version"] is None:
            raise SbomError("Cargo.lock: a [[package]] table has no name or version")
    return packages


def cargo_metadata(root):
    cmd = [os.environ.get("CARGO", "cargo"), "metadata", "--locked", "--format-version", "1"]
    try:
        p = subprocess.run(cmd, cwd=root, capture_output=True, text=True, encoding="utf-8")
    except OSError as e:
        raise SbomError(f"cannot run cargo: {e}")
    if p.returncode != 0:
        raise SbomError(f"`cargo metadata --locked` failed:\n{p.stderr.strip()}")
    return json.loads(p.stdout)


def purl(name, version, source):
    kind = "generic" if source is None else "cargo"
    return f"pkg:{kind}/{quote(name, safe='')}@{quote(version, safe='')}"


def license_choice(pkg):
    """CycloneDX `licenses` for a package. Cargo treats `/` as OR, which is not SPDX, so it is rewritten."""
    expr = pkg.get("license")
    if expr:
        return [{"expression": re.sub(r"\s*/\s*", " OR ", expr.strip())}]
    if pkg.get("license_file"):
        return [{"license": {"name": f"see {pkg['license_file']} in the package"}}]
    return None


def shipped_ids(metadata, root_id):
    """Ids of the packages `root_id` reaches through normal or build dependencies, itself included."""
    edges = {}
    for node in metadata["resolve"]["nodes"]:
        edges[node["id"]] = [
            d["pkg"] for d in node["deps"] if any(k["kind"] != "dev" for k in d["dep_kinds"]) or not d["dep_kinds"]
        ]
    seen = {root_id}
    todo = [root_id]
    while todo:
        for dep in edges.get(todo.pop(), []):
            if dep not in seen:
                seen.add(dep)
                todo.append(dep)
    return seen


def build_bom(lock_packages, metadata, source_date_epoch=None):
    """The CycloneDX document (a dict) for the locked packages, with licences and the graph from `cargo metadata`."""
    by_key = {(p["name"], p["version"], p["source"]): p for p in metadata["packages"]}
    locked = {(p["name"], p["version"], p["source"]): p for p in lock_packages}
    if set(by_key) != set(locked):
        missing = sorted(set(locked) - set(by_key), key=str)
        extra = sorted(set(by_key) - set(locked), key=str)
        raise SbomError(f"Cargo.lock and `cargo metadata` list different packages: only in Cargo.lock {missing}, only in cargo metadata {extra}")
    for _, _, source in locked:
        if source is not None and source not in CRATES_IO:
            raise SbomError(f"{source}: only crates.io is supported (deny.toml allows no other source)")

    id_to_key = {p["id"]: (p["name"], p["version"], p["source"]) for p in metadata["packages"]}
    roots = [i for i in metadata["workspace_members"] if id_to_key[i][0] == ROOT_PACKAGE]
    if len(roots) != 1:
        raise SbomError(f"expected one workspace package named {ROOT_PACKAGE!r}, found {len(roots)}")
    root_id = roots[0]
    shipped = shipped_ids(metadata, root_id)

    def component(key, scope):
        pkg = by_key[key]
        ref = purl(*key)
        c = {"type": "library", "bom-ref": ref, "name": key[0], "version": key[1]}
        if scope:
            c["scope"] = scope
        checksum = locked[key]["checksum"]
        if checksum:
            c["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        licenses = license_choice(pkg)
        if licenses:
            c["licenses"] = licenses
        c["purl"] = ref
        return c

    root_key = id_to_key[root_id]
    components = [
        component(id_to_key[p["id"]], "required" if p["id"] in shipped else "excluded")
        for p in metadata["packages"]
        if p["id"] != root_id
    ]
    components.sort(key=lambda c: (c["name"], c["version"], c["bom-ref"]))
    refs = [c["bom-ref"] for c in components]
    if len(set(refs)) != len(refs):
        raise SbomError("two packages have the same purl")

    depends = {}
    for node in metadata["resolve"]["nodes"]:
        depends[purl(*id_to_key[node["id"]])] = sorted({purl(*id_to_key[d["pkg"]]) for d in node["deps"]})
    root_ref = purl(*root_key)
    dependencies = [{"ref": r, "dependsOn": depends.get(r, [])} for r in sorted([root_ref] + refs)]

    meta = {}
    if source_date_epoch is not None:
        when = datetime.datetime.fromtimestamp(source_date_epoch, datetime.timezone.utc)
        meta["timestamp"] = when.strftime("%Y-%m-%dT%H:%M:%SZ")
    meta["tools"] = {"components": [{"type": "application", "name": "pdfgen tools/sbom.py"}]}
    meta["component"] = component(root_key, None)

    body = {"metadata": meta, "components": components, "dependencies": dependencies}
    serial = uuid.uuid5(uuid.NAMESPACE_URL, json.dumps(body, sort_keys=True, separators=(",", ":")))
    return {
        "$schema": SCHEMA,
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:{serial}",
        "version": 1,
        **body,
    }


def source_date_epoch(env):
    value = env.get("SOURCE_DATE_EPOCH")
    if value is None or value == "":
        return None
    if not re.fullmatch(r"\d+", value):
        raise SbomError(f"SOURCE_DATE_EPOCH={value!r} is not a number of seconds")
    return int(value)


def generate(root, env=None):
    """The SBOM text for the workspace at `root`."""
    env = os.environ if env is None else env
    lock = parse_cargo_lock((root / "Cargo.lock").read_text(encoding="utf-8"))
    bom = build_bom(lock, cargo_metadata(root), source_date_epoch(env))
    return json.dumps(bom, indent=2) + "\n"


def main(argv):
    ap = argparse.ArgumentParser(description="Write a CycloneDX 1.5 SBOM for the Rust workspace.")
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent, help="workspace root (default: this repository)")
    ap.add_argument("-o", "--output", default="-", help="file to write (default: stdout)")
    args = ap.parse_args(argv)
    try:
        text = generate(args.root.resolve())
    except (SbomError, OSError, ValueError) as e:
        print(f"sbom: {e}", file=sys.stderr)
        return 1
    if args.output == "-":
        sys.stdout.write(text)
    else:
        Path(args.output).write_bytes(text.encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
