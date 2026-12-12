#!/usr/bin/env python3
"""Checks that the C header and every wrapper declare the same C ABI as ffi/src/lib.rs.

Run from anywhere: `python3 tools/abi-check.py [--root DIR]`. Exits 0 when all seven declaration sites
(Rust, the C header, C#, Node, Python, Java, Go) agree, 1 on any difference, 2 if a declaration cannot
be parsed.

What is compared, per exported function: the name, the argument count, and each argument and the return
value reduced to a width class: ptr, i32 (any 32-bit integer), i64 (any 64-bit integer, i.e. usize), f32,
void. Signedness and pointee types are NOT compared: Java has no unsigned types and several wrappers
pass every pointer as an untyped one.

Constants are compared for the C header against ffi/src/lib.rs: PDFGEN_OK and every PDFGEN_ERR_* against the
`pub const` values, and every PDFGEN_FONT_* against the position of that font in `Font::ALL` in core/src/lib.rs.
Each wrapper's own copy of the other header families (FONT, LIMIT, META, SLOT, BAND, PDFA, PDFUA, ANNOT, BUTTON, and the
LINK, FIELD_FLAG and HTML flags where it names them) is then compared with the header: an enum, class or constant
block must hold exactly the header's constants of its family, under a name that ends the same way, with the same
value. A wrapper that passes a link kind, a field flag or the HTML bookmark flag as a literal at the call site
(.NET, and Node, Java or Go for some of them) has no declaration to compare; those literals are NOT checked.

Standard library only.
"""
import ast
import re
import sys
from pathlib import Path


class ParseError(Exception):
    pass


def split_args(s):
    """Splits a parameter list on top-level commas."""
    out, depth, cur = [], 0, ""
    for ch in s:
        if ch in "([<":
            depth += 1
        elif ch in ")]>":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def classify(table, raw, where):
    raw = " ".join(raw.split())
    for pred, cls in table:
        if pred(raw):
            return cls
    raise ParseError(f"{where}: unknown type {raw!r}")


# --- Rust (source of truth) ------------------------------------------------------------------------------
RUST_SCALARS = {"i32": "i32", "u32": "i32", "usize": "i64", "f32": "f32"}


def rust(root):
    src = (root / "ffi/src/lib.rs").read_text()
    pat = re.compile(r'#\[no_mangle\]\s*pub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+(\w+)\s*\((.*?)\)\s*(?:->\s*([^{]+?))?\s*\{', re.S)
    fns = {}
    for m in pat.finditer(src):
        name, params, ret = m.group(1), m.group(2), m.group(3)

        def cls(t):
            t = " ".join(t.split())
            if t.startswith("*"):
                return "ptr"
            if t in RUST_SCALARS:
                return RUST_SCALARS[t]
            raise ParseError(f"rust {name}: unknown type {t!r}")

        args = [cls(a.split(":", 1)[1]) for a in split_args(params)]
        fns[name] = (cls(ret) if ret else "void", args)
    total = len(re.findall(r'extern\s+"C"\s+fn', src))
    if total != len(fns):
        raise ParseError(f'rust: {total} extern "C" fns but {len(fns)} are #[no_mangle] exports')
    return fns


# --- C# --------------------------------------------------------------------------------------------------
CS = [
    (lambda t: t == "void", "void"),
    (lambda t: t in ("int", "uint"), "i32"),
    (lambda t: t in ("UIntPtr", "nuint", "ulong", "long"), "i64"),
    (lambda t: t == "float", "f32"),
    (lambda t: t in ("IntPtr", "nint") or t.endswith("[]") or t.startswith("out ") or t.startswith("ref "), "ptr"),
]


def csharp(root):
    src = (root / "dotnet/PdfGen/Native.cs").read_text()
    fns = {}
    for m in re.finditer(r"static\s+extern\s+(\S+)\s+(pdfgen_\w+)\s*\((.*?)\)\s*;", src, re.S):
        ret, name, params = m.groups()
        args = [classify(CS, " ".join(a.split()).rsplit(" ", 1)[0], f"c# {name}") for a in split_args(params)]
        fns[name] = (classify(CS, ret, f"c# {name}"), args)
    return fns


# --- Node (koffi) ----------------------------------------------------------------------------------------
C_TYPES = [
    (lambda t: "*" in t, "ptr"),
    (lambda t: t.split()[-1] == "void", "void"),
    (lambda t: t.split()[-1] in ("int", "int32_t", "uint32_t", "unsigned"), "i32"),
    (lambda t: t.split()[-1] in ("size_t", "uint64_t", "int64_t"), "i64"),
    (lambda t: t.split()[-1] == "float", "f32"),
]


def parse_c_decl(decl, who):
    m = re.match(r"^\s*(.*?)\s*\b(pdfgen_\w+)\s*\((.*)\)\s*$", " ".join(decl.split()), re.S)
    if not m:
        raise ParseError(f"{who}: cannot parse {decl!r}")
    ret, name, params = m.groups()
    args = [] if params.strip() in ("", "void") else [
        classify(C_TYPES, re.sub(r"\b[A-Za-z_]\w*$", "", a).strip() if not a.endswith("*") and " " in a else a, f"{who} {name}")
        for a in split_args(params)
    ]
    return name, (classify(C_TYPES, ret, f"{who} {name}"), args)


def node(root):
    src = (root / "node/src/native.js").read_text()
    return dict(parse_c_decl(m.group(1), "node") for m in re.finditer(r"lib\.func\(\s*'([^']+)'", src))


# --- Go (cgo preamble) -----------------------------------------------------------------------------------
def go(root):
    src = (root / "go/pdfgen.go").read_text()
    pre = src.split('import "C"', 1)[0]
    fns = {}
    for m in re.finditer(r"^((?:const\s+)?\w+\s*\*?\s*pdfgen_\w+\s*\([^;]*?\))\s*;", pre, re.M):
        name, sig = parse_c_decl(m.group(1), "go")
        fns[name] = sig
    return fns


# --- Python (ctypes) -------------------------------------------------------------------------------------
def python(root):
    path = root / "python/pdfgen/_native.py"
    tree = ast.parse(path.read_text())

    def cls(node, name):
        text = ast.unparse(node)
        if text == "None":
            return "void"
        if text in ("C.c_int", "C.c_uint32", "C.c_int32", "C.c_uint"):
            return "i32"
        if text in ("C.c_size_t", "C.c_uint64", "C.c_int64"):
            return "i64"
        if text == "C.c_float":
            return "f32"
        if text in ("_p", "C.c_void_p", "C.c_char_p") or text.startswith("C.POINTER("):
            return "ptr"
        raise ParseError(f"python {name}: unknown ctypes type {text!r}")

    fns = {}
    for n in ast.walk(tree):
        if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id == "_declare":
            name = n.args[0].value
            fns[name] = (cls(n.args[1], name), [cls(a, name) for a in n.args[2:]])
    return fns


# --- Java (Panama) ---------------------------------------------------------------------------------------
JAVA = {"ADDRESS": "ptr", "JAVA_INT": "i32", "JAVA_LONG": "i64", "JAVA_FLOAT": "f32"}


def java(root):
    src = next((root / "java/src/main").rglob("Native.java")).read_text()
    fns = {}
    for m in re.finditer(r'handle\(\s*"(pdfgen_\w+)"\s*,\s*FunctionDescriptor\.(of|ofVoid)\(([^()]*)\)\s*\)', src, re.S):
        name, kind, body = m.groups()
        parts = [p.strip() for p in split_args(body)]
        for p in parts:
            if p not in JAVA:
                raise ParseError(f"java {name}: unknown layout {p!r}")
        if kind == "ofVoid":
            fns[name] = ("void", [JAVA[p] for p in parts])
        else:
            fns[name] = (JAVA[parts[0]], [JAVA[p] for p in parts[1:]])
    return fns


# --- C header (ffi/include/pdfgen.h) ---------------------------------------------------------------------
def header_text(root):
    """The header with block comments removed."""
    src = (root / "ffi/include/pdfgen.h").read_text()
    return re.sub(r"/\*.*?\*/", "", src, flags=re.S)


def header(root):
    src = header_text(root)
    src = re.sub(r"^[ \t]*#.*$", "", src, flags=re.M)
    src = re.sub(r'extern\s+"C"\s*\{', "", src).replace("}", "")
    fns = {}
    for m in re.finditer(r"([^;]*?\bpdfgen_\w+\s*\([^;]*?\))\s*;", src):
        name, sig = parse_c_decl(m.group(1), "header")
        if name in fns:
            raise ParseError(f"header: {name} declared twice")
        fns[name] = sig
    return fns


def expected_constants(root):
    """PDFGEN_* values the header must define, from ffi/src/lib.rs and Font::ALL in core/src/lib.rs."""
    rust_src = (root / "ffi/src/lib.rs").read_text()
    consts = {n: int(v) for n, v in re.findall(r"pub const PDFGEN_(\w+):\s*i32\s*=\s*(-?\d+)\s*;", rust_src)}
    if "OK" not in consts:
        raise ParseError("rust: no PDFGEN_* constants found")
    core_src = (root / "core/src/lib.rs").read_text()
    m = re.search(r"pub const ALL:\s*\[Font;\s*\d+\]\s*=\s*\[(.*?)\]", core_src, re.S)
    if not m:
        raise ParseError("core: cannot find Font::ALL")
    for i, variant in enumerate(re.findall(r"Font::(\w+)", m.group(1))):
        consts["FONT_" + re.sub(r"(?<!^)(?=[A-Z])", "_", variant).upper()] = i
    return consts


def header_constants(root):
    src = header_text(root)
    pat = r"^[ \t]*#[ \t]*define[ \t]+PDFGEN_(\w+)[ \t]+\(?[ \t]*(-?\d+)[ \t]*\)?[ \t]*$"
    return {n: int(v) for n, v in re.findall(pat, src, re.M)}


def constant_problems(root):
    want, have = expected_constants(root), header_constants(root)
    out = []
    for n in sorted(want.keys() - have.keys()):
        out.append(f"header: missing #define PDFGEN_{n} (expected {want[n]})")
    for n in sorted(have.keys() - want.keys()):
        out.append(f"header: defines PDFGEN_{n}, which is neither a ffi/src/lib.rs constant nor a Font::ALL entry")
    for n in sorted(want.keys() & have.keys()):
        if want[n] != have[n]:
            out.append(f"header: PDFGEN_{n} is {have[n]}, expected {want[n]}")
    return out, len(want)


# --- Wrapper constants -----------------------------------------------------------------------------------
CONST_GROUPS = ["FONT", "LIMIT", "META", "SLOT", "BAND", "PDFA", "PDFUA", "ANNOT", "BUTTON", "LINK", "FIELD_FLAG", "HTML", "PERM", "ENCRYPT"]
ENUM_GROUPS = ["FONT", "LIMIT", "META", "SLOT", "BAND", "PDFA", "PDFUA", "ANNOT", "BUTTON", "PERM"]
# Families of bit flags: a wrapper may declare a zero member (`None`), which the header has no constant for.
FLAG_GROUPS = {"PERM"}
# The enum (or class, Object.freeze or typed const block) each wrapper names for a header family.
ENUM_BLOCKS = {
    "Font": "FONT", "PdfFont": "FONT",
    "Limit": "LIMIT", "PdfLimit": "LIMIT",
    "MetadataField": "META", "PdfMetadataField": "META",
    "PageSlot": "SLOT", "PdfPageSlot": "SLOT",
    "Band": "BAND", "PageBand": "BAND", "PdfBand": "BAND",
    "PdfaLevel": "PDFA",
    "PdfUaLevel": "PDFUA",
    "AnnotKind": "ANNOT", "PdfAnnotKind": "ANNOT",
    "ButtonAction": "BUTTON", "PdfButtonAction": "BUTTON",
    "Permission": "PERM", "PdfPermissions": "PERM",
}
# Families a wrapper declares as separate named integers, besides its enums.
NAMED_GROUPS = {"c#": [], "node": ["FIELD_FLAG", "ENCRYPT"], "python": ["LINK", "FIELD_FLAG", "HTML", "ENCRYPT"],
                "java": ["LINK", "HTML", "ENCRYPT"], "go": ["FIELD_FLAG", "HTML"]}


def strip_comments(src):
    return re.sub(r"//.*", "", re.sub(r"/\*.*?\*/", "", src, flags=re.S))


def python_blocks(root):
    out = []
    for rel in ("python/pdfgen/__init__.py", "python/pdfgen/_native.py"):
        named = {}
        for node in ast.parse((root / rel).read_text()).body:
            if isinstance(node, ast.ClassDef) and any(ast.unparse(b).endswith(("IntEnum", "IntFlag")) for b in node.bases):
                if node.name in ENUM_BLOCKS:
                    items = [(s.targets[0].id, s.value.value) for s in node.body
                             if isinstance(s, ast.Assign) and isinstance(s.targets[0], ast.Name)
                             and isinstance(s.value, ast.Constant) and type(s.value.value) is int]
                    out.append((ENUM_BLOCKS[node.name], f"{rel} {node.name}", items))
            elif (isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)
                  and isinstance(node.value, ast.Constant) and type(node.value.value) is int):
                m = re.match(r"(LINK|FIELD_FLAG|HTML|ANNOT|ENCRYPT)_(\w+)$", node.targets[0].id)
                if m:
                    named.setdefault(m.group(1), []).append((m.group(2), node.value.value))
        out += [(g, f"{rel} {g}_*", items) for g, items in named.items()]
    return out


def node_blocks(root):
    src = (root / "node/src/index.js").read_text()
    out = []
    for m in re.finditer(r"export const (\w+) = Object\.freeze\(\{(.*?)\}\)", src, re.S):
        if m.group(1) in ENUM_BLOCKS:
            items = [(k, int(v)) for k, v in re.findall(r"(\w+)\s*:\s*(-?\d+)", strip_comments(m.group(2)))]
            out.append((ENUM_BLOCKS[m.group(1)], f"node/src/index.js {m.group(1)}", items))
    flags = [(k, int(v)) for k, v in re.findall(r"^const FIELD_(\w+) = (\d+);", src, re.M)]
    if flags:
        out.append(("FIELD_FLAG", "node/src/index.js FIELD_*", flags))
    levels = [(k, int(v)) for k, v in re.findall(r"^const ENCRYPT_(\w+) = (\d+);", src, re.M)]
    if levels:
        out.append(("ENCRYPT", "node/src/index.js ENCRYPT_*", levels))
    return out


def go_blocks(root):
    src = (root / "go/pdfgen.go").read_text()
    out = []
    for m in re.finditer(r"^const \(\n(.*?)^\)", src, re.S | re.M):
        typ, items = None, []
        for line in re.sub(r"//.*", "", m.group(1)).splitlines():
            spec = re.match(r"\s*(\w+)(?:\s+(\w+))?(?:\s*=\s*(.+?))?\s*$", line)
            if not spec:
                continue
            name, t, val = spec.groups()
            typ = typ or t
            # `= iota` and a bare name that repeats it are the position of the spec in the block.
            value = len(items) if val in (None, "iota") else (int(val) if re.fullmatch(r"-?\d+", val) else None)
            items.append((name, value))
        if typ in ENUM_BLOCKS:
            out.append((ENUM_BLOCKS[typ], f"go/pdfgen.go {typ}", items))
        elif items and all(n.startswith("fieldFlag") for n, _ in items):
            out.append(("FIELD_FLAG", "go/pdfgen.go fieldFlag*", items))
    html = [(n, int(v)) for n, v in re.findall(r"^const (htmlBookmarks)\s*=\s*(\d+)", src, re.M)]
    if html:
        out.append(("HTML", "go/pdfgen.go htmlBookmarks", html))
    return out


def java_blocks(root):
    out = []
    for path in sorted((root / "java/src/main").rglob("*.java")):
        src = path.read_text()
        rel = path.relative_to(root)
        for m in re.finditer(r"\benum\s+(\w+)[^{]*\{(.*?)^\}", src, re.S | re.M):
            if m.group(1) in ENUM_BLOCKS:
                items = [(k, int(v)) for k, v in re.findall(r"\b([A-Z][A-Z0-9_]*)\((\d+)\)\s*[,;]", strip_comments(m.group(2)))]
                # `ALL`, the union of the flags, is a constant beside the enum members.
                items += [(k, int(v)) for k, v in re.findall(r"\bstatic final int (ALL)\s*=\s*(\d+)\s*;", strip_comments(m.group(2)))]
                out.append((ENUM_BLOCKS[m.group(1)], f"{rel} {m.group(1)}", items))
        named = {}
        for g, k, v in re.findall(r"static final int (LINK|HTML|ENCRYPT)_(\w+)\s*=\s*(\d+);", src):
            named.setdefault(g, []).append((k, int(v)))
        out += [(g, f"{rel} {g}_*", items) for g, items in named.items()]
    return out


def csharp_blocks(root):
    out = []
    src = "\n".join(p.read_text() for p in sorted((root / "dotnet/PdfGen").glob("*.cs")))
    for m in re.finditer(r"\bpublic enum (\w+)\s*\{(.*?)^\}", src, re.S | re.M):
        if m.group(1) in ENUM_BLOCKS:
            items = [(k, int(v)) for k, v in re.findall(r"^\s*(\w+)\s*=\s*(\d+)\s*,?\s*$", strip_comments(m.group(2)), re.M)]
            out.append((ENUM_BLOCKS[m.group(1)], f"dotnet/PdfGen/*.cs {m.group(1)}", items))
    return out


WRAPPER_BLOCKS = [("c#", csharp_blocks), ("node", node_blocks), ("python", python_blocks), ("java", java_blocks),
                  ("go", go_blocks)]


def wrapper_constant_problems(root):
    """Compares the constants each wrapper declares with the header. Returns (problems, number compared)."""
    have = header_constants(root)
    family = {g: {n[len(g) + 1:]: v for n, v in have.items() if n.startswith(g + "_")} for g in CONST_GROUPS}
    norm = lambda s: s.replace("_", "").lower()
    problems, compared = [], 0
    for label, fn in WRAPPER_BLOCKS:
        blocks = fn(root)
        for g in ENUM_GROUPS + NAMED_GROUPS[label]:
            if not any(b[0] == g for b in blocks):
                problems.append(f"{label}: declares no constants for PDFGEN_{g}_*")
        for g, where, items in blocks:
            want = {norm(k): (k, v) for k, v in family[g].items()}
            claimed = set()
            for ident, value in items:
                if g in FLAG_GROUPS and value == 0:
                    continue
                hits = [k for k in want if norm(ident).endswith(k)]
                if not hits:
                    problems.append(f"{label}: {where}: {ident} = {value} matches no PDFGEN_{g}_* constant")
                    continue
                key = max(hits, key=len)
                claimed.add(key)
                name, expected = want[key]
                compared += 1
                if value != expected:
                    problems.append(f"{label}: {where}: {ident} is {value}, PDFGEN_{g}_{name} is {expected}")
            for key in sorted(want.keys() - claimed):
                problems.append(f"{label}: {where}: no constant for PDFGEN_{g}_{want[key][0]}")
    return problems, compared


SITES = [("header", header), ("c#", csharp), ("node", node), ("python", python), ("java", java), ("go", go)]


def main(argv):
    root = Path(__file__).resolve().parent.parent
    if "--root" in argv:
        root = Path(argv[argv.index("--root") + 1]).resolve()
    try:
        truth = rust(root)
        found = {label: fn(root) for label, fn in SITES}
        const_problems, nconst = constant_problems(root)
        wrapper_problems, nwrapper = wrapper_constant_problems(root)
    except (ParseError, OSError, StopIteration) as e:
        print(f"abi-check: cannot parse: {e}", file=sys.stderr)
        return 2
    if not truth:
        print("abi-check: found no exported functions in ffi/src/lib.rs", file=sys.stderr)
        return 2

    problems = const_problems + wrapper_problems
    for label, fns in found.items():
        for name in sorted(truth.keys() - fns.keys()):
            problems.append(f"{label}: missing {name}")
        for name in sorted(fns.keys() - truth.keys()):
            problems.append(f"{label}: declares {name}, which ffi/src/lib.rs does not export")
        for name in sorted(truth.keys() & fns.keys()):
            if truth[name] != fns[name]:
                problems.append(f"{label}: {name} is {fns[name][0]}({', '.join(fns[name][1])}), "
                                f"rust has {truth[name][0]}({', '.join(truth[name][1])})")
    if problems:
        print("abi-check: FAILED")
        print("\n".join("  " + p for p in problems))
        return 1
    print(f"abi-check: ok  {len(truth)} functions agree across rust + {', '.join(found)}; "
          f"{nconst} header constants match; {nwrapper} wrapper constants match the header")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
