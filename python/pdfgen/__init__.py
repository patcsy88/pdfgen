"""Python wrapper over the pdfgen C ABI (ctypes), mirroring the .NET and Node wrappers."""

from __future__ import annotations

import contextlib
import ctypes as C
import datetime
import enum
import os
import threading
import weakref
from collections.abc import Iterable
from typing import NamedTuple

from . import _native as _n

__all__ = [
    "AnnotKind",
    "Band",
    "BandStyle",
    "ButtonAction",
    "CustomFont",
    "EncryptionInfo",
    "Font",
    "Limit",
    "MetadataField",
    "PageNumbering",
    "PageSetup",
    "PageSlot",
    "PdfDocument",
    "PdfError",
    "PdfTable",
    "PdfaLevel",
    "PdfUaLevel",
    "Permission",
    "native_version",
]

MetadataField = _n.MetadataField
PageSlot = _n.PageSlot
Band = _n.Band

_ERR_ARG = -3
_ERR_CORE = -4

_bytes_from_buffer = C.pythonapi.PyBytes_FromStringAndSize
_bytes_from_buffer.restype = C.py_object
_bytes_from_buffer.argtypes = (C.c_void_p, C.c_ssize_t)


class Font(enum.IntEnum):
    """The twelve built-in faces. Values match the C ABI font codes."""

    HELVETICA = 0
    HELVETICA_BOLD = 1
    COURIER = 2
    COURIER_BOLD = 3
    HELVETICA_OBLIQUE = 4
    HELVETICA_BOLD_OBLIQUE = 5
    COURIER_OBLIQUE = 6
    COURIER_BOLD_OBLIQUE = 7
    TIMES_ROMAN = 8
    TIMES_BOLD = 9
    TIMES_ITALIC = 10
    TIMES_BOLD_ITALIC = 11


class Limit(enum.IntEnum):
    """Per-document limits for `PdfDocument.set_limit` / `get_limit`. Values match the C ABI limit ids.

    Each defaults to its ceiling, the highest allowed value. The allowed range is in brackets; `set_limit`
    accepts any value in it, including one above the current value.
    """

    PAGES = 0  # pages in the rendered PDF [1, 10000]
    CONTENT_BYTES = 1  # document-wide total of page content, image data and font files used [1, 268435456]
    COLUMNS = 2  # columns in one table [1, 256]
    FONTS = 3  # custom fonts added with `add_font` [0, 64]
    FONT_FILE_BYTES = 4  # bytes of one font file passed to `add_font` [1, 16777216]


class PdfaLevel(enum.IntEnum):
    """PDF/A levels for `PdfDocument.set_pdfa`. Values match the C ABI `PDFGEN_PDFA_*` ids."""

    OFF = 0  # an ordinary PDF 2.0 file (the default)
    A4 = 4  # PDF/A-4 (ISO 19005-4), base level


class PdfUaLevel(enum.IntEnum):
    """PDF/UA levels for `PdfDocument.set_pdfua`. Values match the C ABI `PDFGEN_PDFUA_*` ids."""

    OFF = 0  # an ordinary PDF 2.0 file (the default)
    UA2 = 2  # PDF/UA-2 (ISO 14289-2), a tagged file


class Permission(enum.IntFlag):
    """Rights for `PdfDocument.set_encryption`, combined with `|`. Values match the C ABI `PDFGEN_PERM_*` ids.

    Each is a bit of the `/P` entry of the file: what a reader grants whoever opened it with the user password
    (the owner password opens it with every right). They are a request that readers may honour or ignore, not
    enforcement: the password is the protection. `ACCESSIBILITY` has NO effect: PDF 2.0 deprecates its bit and
    requires writers to set it, so the file always grants it, and a value with and without it gives the same
    file. Permissions are "restricted" when any of the other seven flags is missing.
    """

    PRINT = 1  # print (P bit 3)
    MODIFY = 2  # change the content (P bit 4)
    COPY = 4  # copy or extract text and graphics (P bit 5)
    ANNOTATE = 8  # add or change annotations (P bit 6)
    FILL_FORMS = 16  # fill in form fields (P bit 9)
    ACCESSIBILITY = 32  # P bit 10: always set whatever is passed; no effect
    ASSEMBLE = 64  # insert, rotate or delete pages (P bit 11)
    PRINT_HQ = 128  # print a faithful copy, with PRINT (P bit 12)
    ALL = 255  # every right (the default of `set_encryption`)


class AnnotKind(enum.IntEnum):
    """Annotation kinds for `PdfDocument.annotate_last`. Values match the C ABI `PDFGEN_ANNOT_*` ids."""

    HIGHLIGHT = 0  # a yellow highlight over each line of a text block
    UNDERLINE = 1  # a red line under each line of a text block
    STRIKEOUT = 2  # a red line through each line of a text block
    NOTE = 3  # a sticky note in the left margin, on a text, image or SVG block


class ButtonAction(enum.IntEnum):
    """Push button actions for `PdfDocument.add_push_button`. Values match the C ABI `PDFGEN_BUTTON_*` ids."""

    NONE = 0  # no action; takes no target
    SUBMIT = 1  # submits the form to the target URL
    RESET = 2  # resets the form; takes no target
    URI = 3  # opens the target URI


class PageSetup(NamedTuple):
    """The page size and margins of `PdfDocument.get_page`, in points."""

    width: float
    height: float
    margin_top: float
    margin_right: float
    margin_bottom: float
    margin_left: float


class PageNumbering(NamedTuple):
    """The numbering of `PdfDocument.get_page_numbering`."""

    first_page_number: int
    skip_first_page: bool


class EncryptionInfo(NamedTuple):
    """The encryption of `PdfDocument.get_encryption`. The passwords are never readable.

    `permissions` is the `Permission` set as passed to `set_encryption`; `Permission(0)` when `enabled` is False.
    """

    enabled: bool
    permissions: Permission


class BandStyle(NamedTuple):
    """The header or footer style of `PdfDocument.get_page_band_style`.

    `font` is a built-in `Font` or the `CustomFont` that `add_font` returned, the same kinds
    `set_page_band_style` takes. `size` is in points (a C float: 9.0 by default).
    """

    font: Font | CustomFont
    size: float


class PdfError(Exception):
    """Raised when the native library reports an error. `code` is the negative PDFGEN_ERR_* value."""

    def __init__(self, code: int, message: str) -> None:
        super().__init__(message)
        self.code = code


def native_version() -> str:
    """Version of the native library."""
    return (_n.version() or b"").decode("utf-8", "replace")


def _check(rc: int) -> None:
    if rc != _n.OK:
        raise PdfError(rc, _n.error_message())


def _utf8(value: str, name: str) -> bytes:
    if not isinstance(value, str):
        raise TypeError(f"{name} must be str, not {type(value).__name__}")
    # `str.encode`, not `value.encode`: a subclass can override the method and answer with a bytes of its own
    # making. The NUL check reads the bytes the native side gets, not the string, whose `__contains__` a subclass
    # can override too.
    data = str.encode(value, "utf-8")
    if b"\0" in data:
        # ctypes would silently cut the string at the NUL.
        raise ValueError(f"{name} must not contain NUL characters")
    return data


def _cells(cells: Iterable[str]) -> tuple[C.Array, int]:
    encoded = [_utf8(c, f"cells[{i}]") for i, c in enumerate(cells)]
    return (C.c_char_p * len(encoded))(*encoded), len(encoded)


def _uint32(value: int, name: str) -> int:
    # ctypes wraps out-of-range integers instead of rejecting them.
    if not isinstance(value, int) or isinstance(value, bool) or not 0 <= value <= 0xFFFFFFFF:
        raise ValueError(f"{name} must be an integer from 0 to 4294967295")
    return value


def _field_flags(required: bool, read_only: bool, multiline: bool, multi_select: bool = False) -> int:
    return (
        (_n.FIELD_FLAG_REQUIRED if required else 0)
        | (_n.FIELD_FLAG_READONLY if read_only else 0)
        | (_n.FIELD_FLAG_MULTILINE if multiline else 0)
        | (_n.FIELD_FLAG_MULTISELECT if multi_select else 0)
    )


def _size_max() -> int:
    # The largest value a C size_t holds here: ctypes silently truncates anything wider (2**32 + 5 -> 5 on 32-bit).
    return (1 << (8 * C.sizeof(C.c_size_t))) - 1


def _size(value: int, name: str) -> int:
    # ctypes wraps out-of-range integers instead of rejecting them.
    top = _size_max()
    if not isinstance(value, int) or isinstance(value, bool) or not 0 <= value <= top:
        raise ValueError(f"{name} must be an integer from 0 to {top}")
    return value


def _limit_id(limit: int) -> int:
    if not isinstance(limit, int) or isinstance(limit, bool) or not -(2**31) <= limit < 2**31:
        raise ValueError("limit must be a Limit or an integer that fits in a C int")
    return int(limit)


def _enum_id(value: int, what: str, name: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not -(2**31) <= value < 2**31:
        raise ValueError(f"{name} must be a {what} or an integer that fits in a C int")
    return int(value)


def _iso(when: datetime.datetime | None, name: str) -> str | None:
    if when is None:
        return None
    if not isinstance(when, datetime.datetime):
        raise TypeError(f"{name} must be datetime, not {type(when).__name__}")
    offset = when.utcoffset()
    if offset is None:
        raise ValueError(f"{name} must be timezone-aware")
    minutes, rest = divmod(offset.total_seconds(), 60)
    if rest:
        raise ValueError(f"{name} offset must be a whole number of minutes")
    minutes = int(minutes)
    if minutes == 0:
        zone = "Z"
    else:
        sign = "+" if minutes > 0 else "-"
        zone = f"{sign}{abs(minutes) // 60:02d}:{abs(minutes) % 60:02d}"
    return (
        f"{when.year:04d}-{when.month:02d}-{when.day:02d}T{when.hour:02d}:{when.minute:02d}:{when.second:02d}{zone}"
    )


def _parse_iso(text: str) -> datetime.datetime:
    """The aware datetime of a date the library returns (`YYYY-MM-DDTHH:MM:SS` + `Z` or `+HH:MM`/`-HH:MM`),
    keeping its offset."""
    if text.endswith("Z"):
        return datetime.datetime.fromisoformat(text[:-1]).replace(tzinfo=datetime.timezone.utc)
    sign = -1 if text[-6] == "-" else 1
    offset = datetime.timedelta(hours=int(text[-5:-3]), minutes=int(text[-2:])) * sign
    return datetime.datetime.fromisoformat(text[:-6]).replace(tzinfo=datetime.timezone(offset))


def _buffer(data: bytes | bytearray | memoryview, name: str) -> bytes:
    if type(data) is bytes:
        return data
    if isinstance(data, (bytes, bytearray, memoryview)):
        # Read through the buffer protocol: a bytes subclass can override __len__ (and __bytes__), and the
        # native side is handed the length of this value together with a pointer to its real storage.
        return bytes(memoryview(data))
    raise TypeError(f"{name} must be bytes, bytearray or memoryview, not {type(data).__name__}")


def _text_or_buffer(data: str | bytes | bytearray | memoryview, name: str) -> bytes:
    """UTF-8 bytes of a `str`, else `_buffer`: exact `bytes` either way, so `len()` is the size of the storage."""
    if isinstance(data, str):
        return str.encode(data, "utf-8")
    return _buffer(data, name)


class _Handle:
    """Owns one native handle; the finalizer frees it if `close()` is never called.

    Every native call runs inside `_use()`, which holds the handle's lock, so `close()` from another
    thread waits for an in-flight call instead of freeing the handle under it. Copying is refused: a copy
    would share the raw handle, and closing either one would free memory the other still uses.
    """

    _free = None  # set by subclasses: the matching *_free function
    _what = ""

    def __init__(self, handle: int) -> None:
        self._handle: int | None = handle
        self._lock = threading.Lock()
        self._finalizer = weakref.finalize(self, type(self)._free, handle)
        # Not at interpreter exit: that callback frees without the lock, while a daemon thread can still be
        # inside a native call on this handle. The OS reclaims the memory at exit anyway.
        self._finalizer.atexit = False

    @contextlib.contextmanager
    def _use(self):
        """Yields the live handle with the lock held; raises ValueError once closed."""
        with self._lock:
            if self._handle is None:
                raise ValueError(f"{self._what} is closed")
            yield self._handle

    def close(self) -> None:
        """Frees the native object. Safe to call more than once, from any thread."""
        with self._lock:
            self._handle = None
            self._finalizer()

    def __copy__(self):
        raise TypeError(f"{self._what} owns a native handle and cannot be copied")

    def __deepcopy__(self, memo):
        raise TypeError(f"{self._what} owns a native handle and cannot be copied")

    def __reduce__(self):
        raise TypeError(f"{self._what} owns a native handle and cannot be pickled")

    def __enter__(self):
        return self

    def __exit__(self, *exc) -> None:
        self.close()


class PdfTable(_Handle):
    """A table under construction. Close it after adding it to a document."""

    _free = staticmethod(_n.table_free)
    _what = "PdfTable"

    def __init__(self, column_widths: Iterable[float], font_size: float = 10.0) -> None:
        widths = [float(w) for w in column_widths]
        arr = (C.c_float * len(widths))(*widths)
        handle = _n.table_new(arr, len(widths), font_size)
        if handle is None:
            raise PdfError(_ERR_ARG, _n.error_message())
        super().__init__(handle)

    def set_header(self, *cells: str) -> PdfTable:
        arr, n = _cells(cells)
        with self._use() as h:
            _check(_n.table_set_header(h, arr, n))
        return self

    def add_row(self, *cells: str) -> PdfTable:
        arr, n = _cells(cells)
        with self._use() as h:
            _check(_n.table_add_row(h, arr, n))
        return self


_FONT_TOKEN = object()


class CustomFont:
    """A TrueType font added to one document with `PdfDocument.add_font`.

    Valid only for `document`; `add_text` on any other document raises ValueError. It keeps its document
    reachable but does not own it: once the document is closed, using the font raises ValueError("... closed").
    Only `PdfDocument.add_font` creates one; `document` and `code` are read-only properties.
    """

    __slots__ = ("_document", "_code", "__weakref__")

    def __init__(self, token: object, document: PdfDocument, code: int) -> None:
        if token is not _FONT_TOKEN:
            raise TypeError("a CustomFont is made by PdfDocument.add_font")
        self._document = document
        self._code = code

    @property
    def document(self) -> PdfDocument:
        return self._document

    @property
    def code(self) -> int:
        return self._code

    def __repr__(self) -> str:
        return f"CustomFont(code={self._code})"


class PdfDocument(_Handle):
    """A document being built. Not thread-safe; use one instance per thread."""

    _free = staticmethod(_n.doc_free)
    _what = "PdfDocument"

    def __init__(self) -> None:
        handle = _n.doc_new()
        if handle is None:
            raise PdfError(_ERR_CORE, "pdfgen_doc_new returned null")
        super().__init__(handle)
        # The fonts handed out by `add_font`, so `get_page_band_style` returns the same object. Weak: a font
        # nobody holds any more is made again on demand, and the document and its fonts form no cycle.
        self._fonts: weakref.WeakValueDictionary[int, CustomFont] = weakref.WeakValueDictionary()

    def _font_code(self, font: int | CustomFont) -> int:
        if isinstance(font, CustomFont):
            if font.document is not self:
                raise ValueError("font belongs to a different document")
            code = font.code
        else:
            code = int(font)
        if not -(2**31) <= code < 2**31:
            raise ValueError("font code does not fit in a C int")
        return code

    def add_text(self, text: str, font: int | CustomFont = Font.HELVETICA, size: float = 12.0) -> PdfDocument:
        """Adds wrapped text in a built-in `Font` (or its int code) or a `CustomFont` from `add_font`.

        A `CustomFont` made by another document raises ValueError: font codes are per document.
        """
        code = self._font_code(font)
        data = _utf8(text, "text")
        with self._use() as h:
            _check(_n.doc_add_text(h, data, code, size))
        return self

    def add_font(self, font: bytes | bytearray | memoryview) -> CustomFont:
        """Adds a TrueType font (a single font with glyf outlines, not CFF/OpenType, a collection or a
        variable font) and returns a handle to pass as `font` to `add_text` on this document only.

        The bytes are copied. Only the glyphs the document uses are embedded. There is no text shaping
        (no kerning, ligatures, bidirectional text or complex scripts). The font's licence is the caller's
        responsibility; a font whose OS/2 fsType forbids embedding or subsetting is rejected with PdfError.
        """
        data = _buffer(font, "font")
        out = C.c_int32(-1)
        with self._use() as h:
            _check(_n.doc_add_font(h, data, len(data), C.byref(out)))
        custom = CustomFont(_FONT_TOKEN, self, out.value)
        self._fonts[out.value] = custom
        return custom

    def name_font(self, name: str, font: CustomFont) -> PdfDocument:
        """Gives a font from `add_font` a name that the CSS `font-family` of `add_html` can use.

        A name is 1 to 64 characters without control characters, commas, quotes or backslashes. Names
        compare without regard to ASCII case or to runs of white space; a regular and a bold face of one
        family are two names, `Name` and `Name Bold`. A bad name, a name already taken, or more than 256
        names raises PdfError (code -3) and changes nothing. A `CustomFont` made by another document raises
        ValueError.
        """
        if not isinstance(font, CustomFont):
            raise TypeError(f"font must be CustomFont, not {type(font).__name__}")
        code = self._font_code(font)
        data = _utf8(name, "name")
        with self._use() as h:
            _check(_n.doc_name_font(h, data, code))
        return self

    def add_page_break(self) -> PdfDocument:
        with self._use() as h:
            _check(_n.doc_add_page_break(h))
        return self

    def set_limit(self, limit: Limit | int, value: int) -> PdfDocument:
        """Sets `limit` to `value`. Each limit starts at its ceiling, which is also its highest allowed value.

        Any `value` in the limit's range (see `Limit`) is accepted, including one above the current value.
        A `value` outside the range, an unknown `limit`, or fonts already added that do not fit (more fonts
        than `FONTS`, a font file larger than `FONT_FILE_BYTES`, or font files together above
        `CONTENT_BYTES`) raises PdfError (code -3) and keeps the old value. A `value` that is negative, not
        an int (bool included) or above the platform size_t maximum raises ValueError.

        Call it before `add_font` and `add_png`: the font limits and the content-bytes limit apply when a font is
        added (`add_font` raises PdfError, code -4, when one is exceeded), and the content-bytes limit when a PNG is
        added (`add_png` raises PdfError, code -4, for a PNG that would decode to more than it leaves); pages,
        columns and content bytes apply when the document is rendered, where exceeding one makes `render` raise
        PdfError (code -4).
        """
        limit_id = _limit_id(limit)
        size = _size(value, "value")
        with self._use() as h:
            _check(_n.doc_set_limit(h, limit_id, size))
        return self

    def get_limit(self, limit: Limit | int) -> int:
        """The current value of `limit`."""
        limit_id = _limit_id(limit)
        out = C.c_size_t()
        with self._use() as h:
            _check(_n.doc_get_limit(h, limit_id, C.byref(out)))
        return out.value

    def set_metadata(self, field: MetadataField | int, value: str | None) -> PdfDocument:
        """Sets one metadata field, or clears it when `value` is None or "".

        Text fields (title, author, subject, keywords, creator, producer) take up to 64 KiB of UTF-8 and no
        control characters other than TAB, LF and CR. LANGUAGE takes a BCP 47 shape such as "en-GB". CREATED
        and MODIFIED take an ISO 8601 string, `YYYY-MM-DDTHH:MM:SS` followed by `Z` or `+HH:MM` / `-HH:MM`,
        without fractional seconds; `set_created` / `set_modified` format one from a datetime.

        A rejected value or unknown field raises PdfError (code -3) and keeps the old value. A `value` that
        is neither str nor None, or that contains NUL, raises TypeError / ValueError.
        Set metadata before `render`; nothing is written for a document that sets none. `get_metadata` reads
        a field back.
        """
        field_id = _enum_id(field, "MetadataField", "field")
        data = None if value is None else _utf8(value, "value")
        with self._use() as h:
            _check(_n.doc_set_metadata(h, field_id, data))
        return self

    def _text(self, call, *args) -> str | None:
        """Runs a native reader that returns a text buffer; None when the value is unset.

        The buffer holds the UTF-8 text and one NUL, and `len` counts that NUL. It is copied, then released
        with `pdfgen_buffer_free(ptr, len)` once, whatever happens. On an error the out values are untouched
        (NULL and 0 here), and freeing them is a no-op.
        """
        data = C.c_void_p()
        length = C.c_size_t()
        with self._use() as h:
            try:
                _check(call(h, *args, C.byref(data), C.byref(length)))
                if not data.value:
                    return None
                return _bytes_from_buffer(data.value, length.value - 1).decode("utf-8")
            finally:
                _n.buffer_free(data, length.value)

    def get_metadata(self, field: MetadataField | int) -> str | None:
        """The value of one metadata field exactly as stored, or None when it is not set (never set, or cleared).

        CREATED and MODIFIED come back as `YYYY-MM-DDTHH:MM:SS` + `Z` or `+HH:MM` / `-HH:MM` (`+00:00` is
        `Z`), a string `set_metadata` accepts; `get_created` / `get_modified` return a datetime. An unknown
        field raises PdfError (code -3).
        """
        return self._text(_n.doc_get_metadata, _enum_id(field, "MetadataField", "field"))

    def get_created(self) -> datetime.datetime | None:
        """The creation date as an aware datetime with the offset it was set with, or None when not set."""
        text = self.get_metadata(MetadataField.CREATED)
        return None if text is None else _parse_iso(text)

    def get_modified(self) -> datetime.datetime | None:
        """The modification date; same rules as `get_created`."""
        text = self.get_metadata(MetadataField.MODIFIED)
        return None if text is None else _parse_iso(text)

    def get_pdfa(self) -> PdfaLevel:
        """The PDF/A level set with `set_pdfa` (`PdfaLevel.OFF` by default)."""
        out = C.c_int32()
        with self._use() as h:
            _check(_n.doc_get_pdfa(h, C.byref(out)))
        return PdfaLevel(out.value)

    def get_pdfua(self) -> PdfUaLevel:
        """The PDF/UA level set with `set_pdfua` (`PdfUaLevel.OFF` by default)."""
        out = C.c_int32()
        with self._use() as h:
            _check(_n.doc_get_pdfua(h, C.byref(out)))
        return PdfUaLevel(out.value)

    def get_encryption(self) -> EncryptionInfo:
        """Whether `render` encrypts, and the permissions as passed to `set_encryption` (`Permission(0)` when
        it does not). The passwords can not be read back."""
        level = C.c_int32()
        permissions = C.c_int32()
        with self._use() as h:
            _check(_n.doc_get_encryption(h, C.byref(level), C.byref(permissions)))
        return EncryptionInfo(level.value == _n.ENCRYPT_AES256, Permission(permissions.value))

    def get_page(self) -> PageSetup:
        """The page size and margins in points, as set by `set_page` (595 x 842 with 50 pt margins by default).
        Values are C floats."""
        out = [C.c_float() for _ in range(6)]
        with self._use() as h:
            _check(_n.doc_get_page(h, *map(C.byref, out)))
        return PageSetup(*(v.value for v in out))

    def get_page_text(self, slot: PageSlot | int) -> str | None:
        """The text of one header or footer slot as set, `{page}`, `{pages}`, `{{` and `}}` unexpanded, or None
        when the slot is empty. An unknown slot raises PdfError (code -3)."""
        return self._text(_n.doc_get_page_text, _enum_id(slot, "PageSlot", "slot"))

    def get_page_band_style(self, band: Band | int) -> BandStyle:
        """The font and size of the header or footer band (Helvetica, 9 pt by default).

        The font is a built-in `Font` or the `CustomFont` from `add_font` (the object `add_font` returned while
        it is alive). An unknown band raises PdfError (code -3).
        """
        band_id = _enum_id(band, "Band", "band")
        code = C.c_int32()
        size = C.c_float()
        with self._use() as h:
            _check(_n.doc_get_page_band_style(h, band_id, C.byref(code), C.byref(size)))
        if code.value < len(Font):
            font: Font | CustomFont = Font(code.value)
        else:
            font = self._fonts.get(code.value)
            if font is None:
                font = self._fonts[code.value] = CustomFont(_FONT_TOKEN, self, code.value)
        return BandStyle(font, size.value)

    def get_page_numbering(self) -> PageNumbering:
        """The number `{page}` shows on the first page (1 by default) and whether the first page has no header
        and footer, as set by `set_page_numbering`."""
        first = C.c_uint32()
        skip = C.c_int32()
        with self._use() as h:
            _check(_n.doc_get_page_numbering(h, C.byref(first), C.byref(skip)))
        return PageNumbering(first.value, bool(skip.value))

    def font_name(self, font: int | CustomFont) -> str:
        """The PostScript name of a built-in `Font` (or its int code) or of a `CustomFont` of this document:
        `Helvetica`, `Helvetica-Bold`, `Courier`, `Courier-Bold`, or the name the font file declares (only
        `A-Za-z0-9_-`, at most 40 characters, else `Embedded`).

        A `CustomFont` made by another document raises ValueError; an unknown int code raises PdfError (code -3).
        """
        name = self._text(_n.doc_font_name, self._font_code(font))
        assert name is not None  # a font always has a name
        return name

    def text_width(self, text: str, font: int | CustomFont = Font.HELVETICA, size: float = 12.0) -> float:
        """The width in points of `text` on one line, as `add_text` would draw it (a C float, so expect a
        rounding error of about 1e-3).

        Built-in faces are measured in WinAnsi: printable ASCII and U+00A0 to U+00FF are themselves, every
        other character (tab, newline, euro, curly quotes, Cyrillic, CJK, emoji) is drawn and measured as `?`,
        once per character. A `CustomFont` is measured by the advances of its glyphs, a character without
        one counting as glyph 0. There is no kerning and no wrapping: a newline is one more character, so
        split a paragraph on "\\n" and take the maximum. `size` must be finite and above 0, else PdfError
        (code -3), as a result that is not finite. A `CustomFont` made by another document raises ValueError.
        """
        code = self._font_code(font)
        data = _utf8(text, "text")
        out = C.c_float()
        with self._use() as h:
            _check(_n.doc_text_width(h, data, code, size, C.byref(out)))
        return out.value

    def set_pdfa(self, level: PdfaLevel | int) -> PdfDocument:
        """Sets the PDF/A level `render` conforms to: `PdfaLevel.OFF` (the default) or `PdfaLevel.A4`.

        A PDF/A file has an XMP stream with the PDF/A identification (even with no metadata), no Info
        dictionary (the dates are in the XMP), an sRGB output intent and the Print flag on link annotations,
        and it embeds every font. The four built-in faces are not embedded, so every piece of text needs a
        `CustomFont` from `add_font` and a table needs `add_table(table, font)`. `render` raises PdfError
        (code -4) with a message that names the block (its zero-based position among the blocks added, and its
        kind) or the band for text or a table in a built-in face, a header or footer with text in a built-in
        face, an SVG with text, or a character the added font has no glyph for (this includes the digits of
        `{page}`). Set the language with `set_metadata` too: PDF/A-4 recommends it.

        A level other than OFF or A4 raises PdfError (code -3) and keeps the old level; one that is not an int
        or does not fit a C int raises ValueError.
        """
        level_id = _enum_id(level, "PdfaLevel", "level")
        with self._use() as h:
            _check(_n.doc_set_pdfa(h, level_id))
        return self

    def set_created(self, when: datetime.datetime | None) -> PdfDocument:
        """Sets the creation date from an aware `datetime`; None clears it.

        A naive datetime raises ValueError (no implicit local time), as does an offset that is not a whole
        number of minutes. Fractional seconds are truncated. A zero offset is written `Z`.
        """
        return self.set_metadata(MetadataField.CREATED, _iso(when, "when"))

    def set_modified(self, when: datetime.datetime | None) -> PdfDocument:
        """Sets the modification date; same rules as `set_created`."""
        return self.set_metadata(MetadataField.MODIFIED, _iso(when, "when"))

    def set_page_text(self, slot: PageSlot | int, text: str | None) -> PdfDocument:
        """Sets the text of one header or footer slot, or clears it when `text` is None or "".

        `text` is one line of UTF-8, at most 1024 bytes, with no control character except TAB (drawn as a
        space). It may hold `{page}` (the page number), `{pages}` (the number of the last page: the first page
        number plus the page count minus 1), and `{{` and `}}` for a literal `{` and `}`; any other brace is
        rejected. Left text starts at x = 50, right text ends at x = 545, centre text is centred on the page.

        A rejected text or unknown slot raises PdfError (code -3) and keeps the old text. A `text` that is
        neither str nor None, or that contains NUL, raises TypeError / ValueError. `render` raises PdfError
        (code -4) if the slots of a band overlap on some page or one is wider than the text width (495 pt by default). Nothing is drawn
        for a document whose slots are all empty.
        """
        slot_id = _enum_id(slot, "PageSlot", "slot")
        data = None if text is None else _utf8(text, "text")
        with self._use() as h:
            _check(_n.doc_set_page_text(h, slot_id, data))
        return self

    def set_page_band_style(self, band: Band | int, font: int | CustomFont, size: float) -> PdfDocument:
        """Sets the font and size of the header or footer band (default Helvetica, 9 pt).

        `font` is a built-in `Font` (or its int code) or a `CustomFont` from `add_font`, as for `add_text`;
        a `CustomFont` made by another document raises ValueError. `size` is 1 to 20 points. An unknown band,
        an unknown font code or a size outside that range (NaN included) raises PdfError (code -3) and keeps
        the old style.
        """
        band_id = _enum_id(band, "Band", "band")
        code = self._font_code(font)
        with self._use() as h:
            _check(_n.doc_set_page_band_style(h, band_id, code, size))
        return self

    def set_page_numbering(self, first_page_number: int, skip_first_page: bool) -> PdfDocument:
        """Sets the number `{page}` shows on the first page (default 1, at most 1000000) and, if
        `skip_first_page`, leaves the first page without header and footer (its number still counts).

        A `first_page_number` above 1000000 raises PdfError (code -3) and keeps the old values; one that is
        negative, not an int (bool included) or above 4294967295 raises ValueError.
        """
        first = _uint32(first_page_number, "first_page_number")
        with self._use() as h:
            _check(_n.doc_set_page_numbering(h, first, 1 if skip_first_page else 0))
        return self

    def set_page(
        self,
        width: float,
        height: float,
        margin_top: float,
        margin_right: float,
        margin_bottom: float,
        margin_left: float,
    ) -> PdfDocument:
        """Sets the page size and margins, in points (1/72 inch). The default is A4, 595 x 842, with 50 pt
        margins on every side; the size is written as the `/MediaBox` of every page.

        `width` and `height` are 72 to 14400. Each margin is 0 or more and finite, and the text area (the
        page less its margins) must stay at least 36 pt wide and 36 pt tall. A value outside these rules
        (NaN and infinity included) raises PdfError (code -3, message "bad dimension: ...") and keeps the
        old page.

        Call it before `add_html`, which sizes tables to the text width when it is called. A header or footer
        baseline stays 30 pt from the page edge whatever the margin. A document that never calls it renders
        as before.
        """
        with self._use() as h:
            _check(_n.doc_set_page(h, width, height, margin_top, margin_right, margin_bottom, margin_left))
        return self

    def add_anchor(self, name: str) -> PdfDocument:
        """Names the current position, as a target for `link_last_to_anchor`.

        The name rules (and duplicates) are checked by `render`, which raises PdfError (code -4) for a bad
        one. A `name` that is not str, or that contains NUL, raises TypeError / ValueError.
        """
        data = _utf8(name, "name")
        with self._use() as h:
            _check(_n.doc_add_anchor(h, data))
        return self

    def add_bookmark(self, title: str, level: int) -> PdfDocument:
        """Adds an outline entry pointing at the current position, nested at `level` 1 to 8.

        A `level` outside 1..8 raises PdfError (code -3) at once. The title and the level order (the first
        bookmark must be level 1, a level may rise by one at a time) are checked by `render`, which raises
        PdfError (code -4). A `title` that is not str, or that contains NUL, raises TypeError / ValueError.
        """
        data = _utf8(title, "title")
        level_id = _enum_id(level, "level", "level")
        with self._use() as h:
            _check(_n.doc_add_bookmark(h, data, level_id))
        return self

    def link_last_to_uri(self, uri: str) -> PdfDocument:
        """Makes the most recently added text, image or SVG block a link to `uri`.

        No such block, a block that already has a link, or a rejected `uri` raises PdfError (code -3).
        """
        data = _utf8(uri, "uri")
        with self._use() as h:
            _check(_n.doc_link_last(h, _n.LINK_URI, data))
        return self

    def link_last_to_anchor(self, name: str) -> PdfDocument:
        """Makes the most recently added text, image or SVG block a link to the anchor `name`.

        Errors as for `link_last_to_uri`; an anchor that does not exist makes `render` raise PdfError (code -4).
        """
        data = _utf8(name, "name")
        with self._use() as h:
            _check(_n.doc_link_last(h, _n.LINK_ANCHOR, data))
        return self

    def set_pdfua(self, level: PdfUaLevel | int) -> PdfDocument:
        """Sets the PDF/UA level `render` conforms to: `PdfUaLevel.OFF` (the default) or `PdfUaLevel.UA2`.

        PDF/UA-2 (ISO 14289-2) makes a tagged file: a structure tree, marked content, the document title and
        language, and the PDF/UA identification in the XMP. `render` raises PdfError (code -4) with a message
        that names the block (its zero-based position among the blocks added, and its kind) for text, a table
        or a header or footer in a built-in face (use `add_font`), a missing title or language (set both with
        `set_metadata`), an image or SVG with neither `alt_last` nor `artifact_last`, a heading level that
        skips (the first heading is 1), or a link on an image with no alternative text. `heading_last`,
        `alt_last` and `artifact_last` are accepted whether or not PDF/UA is on, and ignored when it is off.
        Combines with PDF/A.

        A level other than OFF or UA2 raises PdfError (code -3) and keeps the old level; one that is not an
        int or does not fit a C int raises ValueError.
        """
        level_id = _enum_id(level, "PdfUaLevel", "level")
        with self._use() as h:
            _check(_n.doc_set_pdfua(h, level_id))
        return self

    def set_encryption(
        self,
        user_password: str | None = None,
        owner_password: str | None = None,
        permissions: Permission | int = Permission.ALL,
    ) -> PdfDocument:
        """Encrypts the file `render` writes with AES-256 (the standard security handler of ISO 32000-2,
        revision 6): every string and stream, with a fresh random key and IVs on each render, so two renders of
        one document differ. A document that never calls this renders as before.

        `user_password` opens the file with the rights in `permissions`; `owner_password` opens it with every
        right. A password is UTF-8 of at most 127 bytes with no control character (C0, DEL or C1). None and ""
        are the same, no password; an empty owner password means the same as the user password. `permissions`
        is a `Permission` set (or an int of those flags, 0 to 255) and defaults to `Permission.ALL`.
        `Permission.ACCESSIBILITY` has no effect: PDF 2.0 requires that right, so the file always grants it, and
        a value with and without it gives the same file. The permissions are "restricted" when any of the other
        seven flags is missing (every flag but ACCESSIBILITY, 223, is not restricted).

        A file that protects nothing is refused, with PdfError (code -4) and the reason in the message:

        - the user password is empty and the permissions are not restricted: anyone could open the file with
          every right;
        - the permissions are restricted and the owner password is empty or equal to the user password (this
          includes both empty): whoever opens the file as the user is also the owner, so the restrictions bind
          nobody;
        - a password has a control character (C0, DEL or C1): SASLprep forbids them, so a strict reader could
          never reproduce the password. NUL is rejected here, before the call (see below).

        An empty user password with a different, non-empty owner password and restricted permissions is valid:
        anyone can open the file, only the owner can change or copy it. The same password for both with
        unrestricted permissions is accepted too, as there is nothing to defeat.

        The permissions are a request that readers may ignore: some readers and tools do not honour them, and
        the password is the protection.

        SASLprep (RFC 4013, which ISO 32000-2 asks for) is not implemented: a password is used as its UTF-8
        bytes, so one that is not in NFC form, or that a reader maps differently, will not open there. Use
        printable ASCII for a password that must open everywhere.

        PDF/A forbids encryption: `render` raises PdfError (code -4) for a PDF/A document. A PDF/UA document is
        encrypted with any permissions.

        A password over 127 bytes, or `permissions` outside 0 to 255, raises PdfError (code -3). A refused call
        keeps the earlier setting. A password that is neither str nor None (bytes included) raises TypeError.
        One that contains NUL raises ValueError (a C string ends at the NUL, so the file would silently open
        with a shorter password), and a lone surrogate raises UnicodeEncodeError, a ValueError, as for every
        string; neither reaches the native library. `permissions` that is not an int or does not fit a C int
        raises ValueError. `clear_encryption` switches encryption off again.
        """
        user = None if user_password is None else _utf8(user_password, "user_password")
        owner = None if owner_password is None else _utf8(owner_password, "owner_password")
        permission_bits = _enum_id(permissions, "Permission", "permissions")
        with self._use() as h:
            _check(_n.doc_set_encryption(h, _n.ENCRYPT_AES256, user, owner, permission_bits))
        return self

    def clear_encryption(self) -> PdfDocument:
        """Switches encryption off: `render` writes an unencrypted file again (the default). Harmless when
        `set_encryption` was never called."""
        with self._use() as h:
            _check(_n.doc_set_encryption(h, _n.ENCRYPT_OFF, None, None, 0))
        return self

    def heading_last(self, level: int) -> PdfDocument:
        """Makes the most recently added text block a heading of `level` 1 to 6 (default: a paragraph).

        A level outside 1..6, no block, a last block that is not text, or one that already has a role raises
        PdfError (code -3) and leaves the document unchanged; a `level` that is not an int or does not fit a
        C int raises ValueError.
        """
        level_id = _enum_id(level, "level", "level")
        with self._use() as h:
            _check(_n.doc_heading_last(h, level_id))
        return self

    def alt_last(self, text: str) -> PdfDocument:
        """Gives the most recently added image or SVG block alternative text: 1 to 1024 bytes of UTF-8
        without control characters other than TAB, LF and CR.

        A rejected text, no block, a last block that is not an image or SVG, or one that already has a role
        raises PdfError (code -3). A `text` that is not str, or that contains NUL, raises TypeError /
        ValueError.
        """
        data = _utf8(text, "text")
        with self._use() as h:
            _check(_n.doc_alt_last(h, data))
        return self

    def artifact_last(self) -> PdfDocument:
        """Marks the most recently added image, SVG or text block as decorative: an artifact, skipped by
        assistive technology.

        No block, a last block of another kind, or one that already has a role raises PdfError (code -3).
        """
        with self._use() as h:
            _check(_n.doc_artifact_last(h))
        return self

    def annotate_last(self, kind: AnnotKind | int, contents: str) -> PdfDocument:
        """Annotates the most recently added block. `contents` is the annotation's text, 1 to 4096 bytes.

        `AnnotKind.HIGHLIGHT`, `UNDERLINE` and `STRIKEOUT` mark every line of a text block; `NOTE` goes on a
        text, image or SVG block. A block carries at most one annotation of each kind and may also be a link.
        An unknown kind, a rejected text, no block, a last block the kind does not apply to or a repeated kind
        raises PdfError (code -3) with the reason, and leaves the document unchanged. A `contents` that is not
        str, or that contains NUL, raises TypeError / ValueError.
        """
        kind_id = _enum_id(kind, "AnnotKind", "kind")
        data = _utf8(contents, "contents")
        with self._use() as h:
            _check(_n.doc_annotate_last(h, kind_id, data))
        return self

    def add_text_field(
        self,
        name: str,
        value: str | None = None,
        *,
        width: float = 200.0,
        height: float = 20.0,
        required: bool = False,
        read_only: bool = False,
        multiline: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds a text field holding `value` (None: empty) as a block at the left margin, `width` by `height`
        points (8 to 495 by 8 to 700).

        A `multiline` field takes LF in its value. The field rules (name of 1 to 128 printable ASCII bytes
        without '.', unique in the document; sizes; value; `tooltip` of 1 to 256 bytes) are checked by `render`,
        which raises PdfError (code -4) with the reason. A `width` or `height` that is not finite and above 0
        raises PdfError (code -3) at once. Strings that are not str, or that contain NUL, raise TypeError /
        ValueError. PDF/UA mode needs a tooltip and refuses text fields; PDF/A mode refuses every field.
        """
        flags = _field_flags(required, read_only, multiline)
        name_b = _utf8(name, "name")
        value_b = None if value is None else _utf8(value, "value")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_text_field(h, name_b, value_b, width, height, flags, tip_b))
        return self

    def add_checkbox(
        self,
        name: str,
        *,
        checked: bool = False,
        size: float = 14.0,
        required: bool = False,
        read_only: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds a check box as a block, a square of `size` points (8 to 100). Errors as for `add_text_field`."""
        flags = _field_flags(required, read_only, False)
        name_b = _utf8(name, "name")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_checkbox(h, name_b, 1 if checked else 0, size, flags, tip_b))
        return self

    def add_radio(
        self,
        group: str,
        export_value: str,
        *,
        selected: bool = False,
        size: float = 14.0,
        required: bool = False,
        read_only: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds one radio button of the group `group` (the field's name) as a block, a square of `size` points
        (8 to 100). `export_value` is the group's value when this button is `selected`; add the buttons of a
        group one after the other. At most one button of a group is selected and each has its own
        `export_value` (1 to 64 printable ASCII bytes without '/'), checked by `render`. Errors as for
        `add_text_field`.
        """
        flags = _field_flags(required, read_only, False)
        group_b = _utf8(group, "group")
        export_b = _utf8(export_value, "export_value")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_radio(h, group_b, export_b, 1 if selected else 0, size, flags, tip_b))
        return self

    def add_dropdown(
        self,
        name: str,
        options: Iterable[str],
        *,
        selected: int | None = None,
        width: float = 200.0,
        height: float = 20.0,
        required: bool = False,
        read_only: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds a drop-down of `options` (1 to 256 strings of 1 to 256 bytes) as a block. `selected` is the
        index of the chosen option or None. A negative `selected` raises PdfError (code -3); one past the
        options is checked by `render` (code -4). Errors as for `add_text_field`; an `options` that is a
        single str raises TypeError.
        """
        if isinstance(options, str):
            raise TypeError("options must be an iterable of str, not str")
        flags = _field_flags(required, read_only, False)
        name_b = _utf8(name, "name")
        arr, n = _cells(options)
        if selected is None:
            sel = -1
        elif isinstance(selected, int) and not isinstance(selected, bool) and -(2**31) <= selected < 2**31:
            sel = selected  # a negative value other than -1 is refused by the library
        else:
            raise ValueError("selected must be None or an integer index that fits a C int")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_dropdown(h, name_b, arr, n, sel, width, height, flags, tip_b))
        return self

    def add_listbox(
        self,
        name: str,
        options: Iterable[str],
        *,
        selected: Iterable[int] = (),
        width: float = 200.0,
        height: float = 80.0,
        required: bool = False,
        read_only: bool = False,
        multi_select: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds a list box of `options` (1 to 256 strings of 1 to 256 bytes) as a block. `selected` holds the
        indexes of the chosen options (empty: none); a negative index raises PdfError (code -3), one past the
        options, or several without `multi_select`, is checked by `render` (code -4). Errors as for
        `add_text_field`; an `options` that is a single str raises TypeError.
        """
        if isinstance(options, str):
            raise TypeError("options must be an iterable of str, not str")
        flags = _field_flags(required, read_only, False, multi_select)
        name_b = _utf8(name, "name")
        arr, n = _cells(options)
        indexes = list(selected)
        for i in indexes:
            if not isinstance(i, int) or isinstance(i, bool) or not -(2**31) <= i < 2**31:
                raise ValueError("selected must hold integer indexes that fit a C int")
        sel = (C.c_int32 * len(indexes))(*indexes)  # a negative index is refused by the library
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_listbox(h, name_b, arr, n, sel, len(indexes), width, height, flags, tip_b))
        return self

    def add_push_button(
        self,
        name: str,
        caption: str,
        action: ButtonAction | int = ButtonAction.NONE,
        target: str | None = None,
        *,
        width: float = 120.0,
        height: float = 24.0,
        required: bool = False,
        read_only: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds a push button labelled `caption` as a block. `target` (None: none) is the URL of a SUBMIT or
        the URI of a URI action; it is required for those (a missing one raises PdfError, code -1) and must be
        None for NONE and RESET (else PdfError, code -3). An unknown `action` raises PdfError (code -3). Errors
        as for `add_text_field`.
        """
        flags = _field_flags(required, read_only, False)
        name_b = _utf8(name, "name")
        caption_b = _utf8(caption, "caption")
        action_id = _enum_id(action, "ButtonAction", "action")
        target_b = None if target is None else _utf8(target, "target")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_push_button(h, name_b, caption_b, action_id, target_b, width, height, flags, tip_b))
        return self

    def add_signature_field(
        self,
        name: str,
        *,
        width: float = 200.0,
        height: float = 50.0,
        required: bool = False,
        read_only: bool = False,
        tooltip: str | None = None,
    ) -> PdfDocument:
        """Adds an empty signature field as a block, `width` by `height` points. Errors as for
        `add_text_field`."""
        flags = _field_flags(required, read_only, False)
        name_b = _utf8(name, "name")
        tip_b = None if tooltip is None else _utf8(tooltip, "tooltip")
        with self._use() as h:
            _check(_n.doc_add_signature_field(h, name_b, width, height, flags, tip_b))
        return self

    def add_raw_image(
        self, width: int, height: int, channels: int, pixels: bytes | bytearray | memoryview, width_pt: float
    ) -> PdfDocument:
        """Adds 8-bit RGB (`channels` = 3) or gray (1) pixels, drawn `width_pt` points wide."""
        data = _buffer(pixels, "pixels")
        with self._use() as h:
            _check(
                _n.doc_add_image_raw(
                    h,
                    _uint32(width, "width"),
                    _uint32(height, "height"),
                    _uint32(channels, "channels"),
                    data,
                    len(data),
                    width_pt,
                )
            )
        return self

    def add_jpeg(self, jpeg: bytes | bytearray | memoryview, width_pt: float) -> PdfDocument:
        data = _buffer(jpeg, "jpeg")
        with self._use() as h:
            _check(_n.doc_add_image_jpeg(h, data, len(data), width_pt))
        return self

    def add_png(self, png: bytes | bytearray | memoryview, width_pt: float) -> PdfDocument:
        """Adds a PNG, `width_pt` points wide; the height follows its aspect ratio.

        Any colour type and bit depth is accepted. An alpha channel or a `tRNS` chunk becomes a soft mask. A file
        that is not a PNG the engine can read, or that would decode to more than `Limit.CONTENT_BYTES` leaves after
        the image data the document already holds (refused before it is inflated), raises PdfError (code -4) and
        the document is unchanged. A `width_pt` that is not finite and above 0 raises PdfError (code -3).
        """
        data = _buffer(png, "png")
        with self._use() as h:
            _check(_n.doc_add_image_png(h, data, len(data), width_pt))
        return self

    def add_svg(self, svg: bytes | bytearray | memoryview | str, width_pt: float) -> PdfDocument:
        """Adds an SVG as vector graphics, `width_pt` points wide; the height follows its aspect ratio.

        `svg` is UTF-8 SVG text: a `str` (encoded here) or bytes. It is parsed now: a document outside the
        supported subset (see the README), malformed XML or one over the limits raises PdfError (code -4) with the
        line and the feature in the message, and the document is unchanged. So does an SVG that would take all the
        SVGs of the document past a document-wide total (see the README), with the total in the message and no line.
        A `width_pt` that is not finite and above 0 raises PdfError (code -3).
        """
        data = _text_or_buffer(svg, "svg")
        with self._use() as h:
            _check(_n.doc_add_svg(h, data, len(data), width_pt))
        return self

    def add_html(self, html: bytes | bytearray | memoryview | str, bookmarks: bool = False) -> PdfDocument:
        """Parses a page or fragment of HTML and appends its blocks, in order.

        Headings, paragraphs, lists, tables, links and the rest of the documented subset of HTML and CSS
        (see the README) are accepted; anything outside it, and any HTML over 16 MiB, raises PdfError
        (code -4) with the line and the feature in the message, and the document is unchanged. With
        `bookmarks` each heading `h1` to `h6` also gets a bookmark. The page may name fonts added with
        `name_font` in `font-family`. `html` is UTF-8 text: a `str` (encoded here; a lone surrogate raises
        UnicodeEncodeError) or bytes.
        """
        data = _text_or_buffer(html, "html")
        with self._use() as h:
            _check(_n.doc_add_html(h, data, len(data), _n.HTML_BOOKMARKS if bookmarks else 0))
        return self

    def add_table(self, table: PdfTable, font: CustomFont | None = None) -> PdfDocument:
        """Copies the table into the document; the caller still owns `table`.

        With a `CustomFont` from `add_font` on this document, the header and the body are set in that font
        (widths come from its advances; an added font is one face, so the header is not bold and its grey
        shading marks it). A `CustomFont` made by another document raises ValueError. Without `font` the table
        is set in Helvetica; a built-in `Font` there raises PdfError (code -3).
        """
        if not isinstance(table, PdfTable):
            raise TypeError(f"table must be PdfTable, not {type(table).__name__}")
        code = None if font is None else self._font_code(font)
        # Lock order is always document, then table; nothing locks them the other way round.
        with self._use() as h, table._use() as th:
            if code is None:
                _check(_n.doc_add_table(h, th))
            else:
                _check(_n.doc_add_table_with_font(h, th, code))
        return self

    def render(self) -> bytes:
        """Lays out the document and returns the PDF bytes."""
        data = C.c_void_p()
        length = C.c_size_t()
        with self._use() as h:
            _check(_n.doc_render(h, C.byref(data), C.byref(length)))
        try:
            # `C.c_ubyte * n` would build and cache, for good, a new array type for every distinct PDF size, and
            # string_at takes a C int size that cuts anything over 2 GiB; PyBytes_FromStringAndSize has neither.
            return _bytes_from_buffer(data.value, length.value)
        finally:
            _n.buffer_free(data, length.value)

    def save(self, path: str | os.PathLike) -> None:
        """Renders the document and writes it to `path`. A failed render leaves an existing file untouched."""
        pdf = self.render()
        with open(path, "wb") as f:
            f.write(pdf)
