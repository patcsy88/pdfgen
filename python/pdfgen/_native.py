"""Raw ctypes declarations for the pdfgen_ffi C ABI. Use the names exported by `pdfgen` instead."""

import ctypes as C
import enum
import os
import sys
from pathlib import Path

OK = 0

_EXT = {"win32": ".dll", "darwin": ".dylib"}.get(sys.platform, ".so")
_PREFIX = "" if sys.platform == "win32" else "lib"


def _library_path() -> Path:
    # PDFGEN_LIB overrides the default. Made absolute so the existence check and the load see the same file:
    # a bare name would otherwise be handed to dlopen, which searches the loader path instead of the cwd.
    override = os.environ.get("PDFGEN_LIB")
    if override:
        return Path(override).resolve()
    # The default is the workspace's release build, valid only in a source checkout, which has the layout
    # <repo>/python/pdfgen/_native.py next to <repo>/ffi. Any other copy (installed, vendored) has some other
    # directory two levels up, shared with other packages or workspaces; loading code from there would run
    # whatever file sits at that path. The directory names are checked as well as ffi/Cargo.toml, so a copy
    # that merely sits two levels below an unrelated Rust workspace does not match.
    here = Path(__file__).resolve()
    repo = here.parents[2]
    in_checkout = (
        here.parent.name == "pdfgen"
        and here.parents[1].name == "python"
        and (repo / "ffi" / "Cargo.toml").is_file()
    )
    if not in_checkout:
        raise OSError(
            "pdfgen native library location is unknown: this copy of pdfgen is not in a source checkout; "
            f"set PDFGEN_LIB to the path of {_PREFIX}pdfgen_ffi{_EXT}"
        )
    return repo / "target" / "release" / f"{_PREFIX}pdfgen_ffi{_EXT}"


def _load() -> C.CDLL:
    path = _library_path()
    if not path.exists():
        raise OSError(
            f"pdfgen native library not found at {path}; "
            "run `cargo build --release -p ffi` or set PDFGEN_LIB"
        )
    return C.CDLL(str(path))


lib = _load()


def _declare(name: str, restype, *argtypes):
    fn = getattr(lib, name)
    fn.restype = restype
    fn.argtypes = list(argtypes)
    return fn



class MetadataField(enum.IntEnum):
    """Metadata field ids; values match the PDFGEN_META_* constants of the C ABI."""

    TITLE = 0
    AUTHOR = 1
    SUBJECT = 2
    KEYWORDS = 3
    CREATOR = 4
    PRODUCER = 5
    LANGUAGE = 6
    CREATED = 7
    MODIFIED = 8


class PageSlot(enum.IntEnum):
    """Header and footer text slots; values match the PDFGEN_SLOT_* constants of the C ABI."""

    HEADER_LEFT = 0
    HEADER_CENTER = 1
    HEADER_RIGHT = 2
    FOOTER_LEFT = 3
    FOOTER_CENTER = 4
    FOOTER_RIGHT = 5


class Band(enum.IntEnum):
    """Header and footer bands; values match the PDFGEN_BAND_* constants of the C ABI."""

    HEADER = 0
    FOOTER = 1


_p = C.c_void_p

last_error = _declare("pdfgen_last_error", C.c_char_p)
version = _declare("pdfgen_version", C.c_char_p)

doc_new = _declare("pdfgen_doc_new", _p)
doc_free = _declare("pdfgen_doc_free", None, _p)
doc_add_text = _declare("pdfgen_doc_add_text", C.c_int, _p, C.c_char_p, C.c_int, C.c_float)
doc_add_font = _declare("pdfgen_doc_add_font", C.c_int, _p, _p, C.c_size_t, C.POINTER(C.c_int32))
doc_add_page_break = _declare("pdfgen_doc_add_page_break", C.c_int, _p)
doc_add_image_raw = _declare(
    "pdfgen_doc_add_image_raw", C.c_int, _p, C.c_uint32, C.c_uint32, C.c_uint32, _p, C.c_size_t, C.c_float
)
doc_add_image_jpeg = _declare("pdfgen_doc_add_image_jpeg", C.c_int, _p, _p, C.c_size_t, C.c_float)
doc_add_image_png = _declare("pdfgen_doc_add_image_png", C.c_int, _p, _p, C.c_size_t, C.c_float)
doc_add_svg = _declare("pdfgen_doc_add_svg", C.c_int, _p, _p, C.c_size_t, C.c_float)
doc_name_font = _declare("pdfgen_doc_name_font", C.c_int32, _p, C.c_char_p, C.c_int32)
doc_add_html = _declare("pdfgen_doc_add_html", C.c_int32, _p, _p, C.c_size_t, C.c_int32)
doc_set_limit = _declare("pdfgen_doc_set_limit", C.c_int32, _p, C.c_int32, C.c_size_t)
doc_get_limit = _declare("pdfgen_doc_get_limit", C.c_int32, _p, C.c_int32, C.POINTER(C.c_size_t))
doc_set_metadata = _declare("pdfgen_doc_set_metadata", C.c_int32, _p, C.c_int32, C.c_char_p)
doc_set_page_text = _declare("pdfgen_doc_set_page_text", C.c_int32, _p, C.c_int32, C.c_char_p)
doc_set_page_band_style = _declare(
    "pdfgen_doc_set_page_band_style", C.c_int32, _p, C.c_int32, C.c_int32, C.c_float
)
doc_set_page_numbering = _declare("pdfgen_doc_set_page_numbering", C.c_int32, _p, C.c_uint32, C.c_int32)
doc_set_page = _declare(
    "pdfgen_doc_set_page", C.c_int32, _p, C.c_float, C.c_float, C.c_float, C.c_float, C.c_float, C.c_float
)
doc_add_anchor = _declare("pdfgen_doc_add_anchor", C.c_int32, _p, C.c_char_p)
doc_add_bookmark = _declare("pdfgen_doc_add_bookmark", C.c_int32, _p, C.c_char_p, C.c_int32)
doc_link_last = _declare("pdfgen_doc_link_last", C.c_int32, _p, C.c_int32, C.c_char_p)
doc_set_pdfua = _declare("pdfgen_doc_set_pdfua", C.c_int32, _p, C.c_int32)
doc_heading_last = _declare("pdfgen_doc_heading_last", C.c_int32, _p, C.c_int32)
doc_alt_last = _declare("pdfgen_doc_alt_last", C.c_int32, _p, C.c_char_p)
doc_artifact_last = _declare("pdfgen_doc_artifact_last", C.c_int32, _p)
doc_annotate_last = _declare("pdfgen_doc_annotate_last", C.c_int32, _p, C.c_int32, C.c_char_p)
doc_add_text_field = _declare(
    "pdfgen_doc_add_text_field", C.c_int32, _p, C.c_char_p, C.c_char_p, C.c_float, C.c_float, C.c_int32, C.c_char_p
)
doc_add_checkbox = _declare(
    "pdfgen_doc_add_checkbox", C.c_int32, _p, C.c_char_p, C.c_int32, C.c_float, C.c_int32, C.c_char_p
)
doc_add_radio = _declare(
    "pdfgen_doc_add_radio", C.c_int32, _p, C.c_char_p, C.c_char_p, C.c_int32, C.c_float, C.c_int32, C.c_char_p
)
doc_add_dropdown = _declare(
    "pdfgen_doc_add_dropdown",
    C.c_int32,
    _p,
    C.c_char_p,
    _p,
    C.c_size_t,
    C.c_int32,
    C.c_float,
    C.c_float,
    C.c_int32,
    C.c_char_p,
)

doc_add_listbox = _declare(
    "pdfgen_doc_add_listbox",
    C.c_int32,
    _p,
    C.c_char_p,
    _p,
    C.c_size_t,
    _p,
    C.c_size_t,
    C.c_float,
    C.c_float,
    C.c_int32,
    C.c_char_p,
)
doc_add_push_button = _declare(
    "pdfgen_doc_add_push_button",
    C.c_int32,
    _p,
    C.c_char_p,
    C.c_char_p,
    C.c_int32,
    C.c_char_p,
    C.c_float,
    C.c_float,
    C.c_int32,
    C.c_char_p,
)
doc_add_signature_field = _declare(
    "pdfgen_doc_add_signature_field", C.c_int32, _p, C.c_char_p, C.c_float, C.c_float, C.c_int32, C.c_char_p
)

ANNOT_HIGHLIGHT = 0
ANNOT_UNDERLINE = 1
ANNOT_STRIKEOUT = 2
ANNOT_NOTE = 3
FIELD_FLAG_REQUIRED = 1
FIELD_FLAG_READONLY = 2
FIELD_FLAG_MULTILINE = 4
FIELD_FLAG_MULTISELECT = 8
BUTTON_NONE = 0
BUTTON_SUBMIT = 1
BUTTON_RESET = 2
BUTTON_URI = 3
HTML_BOOKMARKS = 1
ENCRYPT_OFF = 0
ENCRYPT_AES256 = 1

LINK_URI = 0
LINK_ANCHOR = 1

table_new = _declare("pdfgen_table_new", _p, _p, C.c_size_t, C.c_float)
table_free = _declare("pdfgen_table_free", None, _p)
table_set_header = _declare("pdfgen_table_set_header", C.c_int, _p, _p, C.c_size_t)
table_add_row = _declare("pdfgen_table_add_row", C.c_int, _p, _p, C.c_size_t)
doc_add_table = _declare("pdfgen_doc_add_table", C.c_int, _p, _p)
doc_add_table_with_font = _declare("pdfgen_doc_add_table_with_font", C.c_int, _p, _p, C.c_int32)
doc_set_pdfa = _declare("pdfgen_doc_set_pdfa", C.c_int32, _p, C.c_int32)
doc_set_encryption = _declare(
    "pdfgen_doc_set_encryption", C.c_int32, _p, C.c_int32, C.c_char_p, C.c_char_p, C.c_int32
)

doc_render = _declare(
    "pdfgen_doc_render", C.c_int, _p, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)
)
buffer_free = _declare("pdfgen_buffer_free", None, _p, C.c_size_t)
doc_get_page = _declare(
    "pdfgen_doc_get_page",
    C.c_int32,
    _p,
    C.POINTER(C.c_float),
    C.POINTER(C.c_float),
    C.POINTER(C.c_float),
    C.POINTER(C.c_float),
    C.POINTER(C.c_float),
    C.POINTER(C.c_float),
)
doc_get_metadata = _declare(
    "pdfgen_doc_get_metadata", C.c_int32, _p, C.c_int32, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)
)
doc_get_page_text = _declare(
    "pdfgen_doc_get_page_text", C.c_int32, _p, C.c_int32, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)
)
doc_get_page_band_style = _declare(
    "pdfgen_doc_get_page_band_style", C.c_int32, _p, C.c_int32, C.POINTER(C.c_int32), C.POINTER(C.c_float)
)
doc_get_page_numbering = _declare(
    "pdfgen_doc_get_page_numbering", C.c_int32, _p, C.POINTER(C.c_uint32), C.POINTER(C.c_int32)
)
doc_get_pdfa = _declare("pdfgen_doc_get_pdfa", C.c_int32, _p, C.POINTER(C.c_int32))
doc_get_pdfua = _declare("pdfgen_doc_get_pdfua", C.c_int32, _p, C.POINTER(C.c_int32))
doc_get_encryption = _declare(
    "pdfgen_doc_get_encryption", C.c_int32, _p, C.POINTER(C.c_int32), C.POINTER(C.c_int32)
)
doc_font_name = _declare(
    "pdfgen_doc_font_name", C.c_int32, _p, C.c_int32, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)
)
doc_text_width = _declare(
    "pdfgen_doc_text_width", C.c_int32, _p, C.c_char_p, C.c_int32, C.c_float, C.POINTER(C.c_float)
)


def error_message() -> str:
    """The calling thread's last native error message."""
    return (last_error() or b"").decode("utf-8", "replace")
