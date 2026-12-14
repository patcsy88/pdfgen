"""Tests for the ctypes wrapper. Every PDF is written to python/test-output/ and must pass
`qpdf --check`; the Arlington and content-stream checks then run over the whole directory via
`PDFGEN_CHECK_DIR=python/test-output cargo test -p pdfgen-core --test external_pdfs`.
qpdf is not a PDF 2.0 conformance validator; see README.md for what the checks cover.
"""

import datetime
import copy
import ctypes
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import pdfgen
from pdfgen import (
    AnnotKind,
    ButtonAction,
    Band,
    CustomFont,
    Font,
    Limit,
    MetadataField,
    PageSetup,
    PageSlot,
    PdfDocument,
    PdfError,
    PdfTable,
    PdfaLevel,
    PdfUaLevel,
    Permission,
    native_version,
)
from pdfgen import _native

OUT = Path(__file__).resolve().parents[1] / "test-output"


def setUpModule() -> None:
    if shutil.which("qpdf") is None:
        raise RuntimeError("qpdf must be installed to run these tests (apt install qpdf)")
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)


def qpdf(*args: str) -> tuple[int, str]:
    r = subprocess.run(["qpdf", *args], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


def checked(name: str, pdf: bytes) -> Path:
    """Writes the PDF to test-output/, requires `qpdf --check` to exit 0, returns the path."""
    path = OUT / name
    path.write_bytes(pdf)
    status, output = qpdf("--check", str(path))
    assert status == 0, f"qpdf --check exited {status} for {name}:\n{output}"
    return path


def page_count(path: Path) -> int:
    status, output = qpdf("--show-npages", str(path))
    assert status == 0, output
    return int(output.strip())


def qdf(path: Path, password: str | None = None) -> str:
    """The PDF with all streams and object streams decompressed, as text (decrypted with `password` if given)."""
    out = path.with_suffix(".qdf")
    decrypt = [] if password is None else ["--decrypt", f"--password={password}"]
    status, output = qpdf("--qdf", "--object-streams=disable", *decrypt, str(path), str(out))
    assert status in (0, 3), output
    text = out.read_text("latin-1")
    out.unlink()
    return text


def gradient(w: int, h: int, channels: int) -> bytes:
    return bytes((i * 7) & 0xFF for i in range(w * h * channels))


def gray_jpeg(w: int, h: int) -> bytes:
    """Minimal valid baseline grayscale JPEG (flat mid-gray); w and h multiples of 8.

    One 8x8 block is a DC code "0" plus an EOB code "0", each a 1-bit Huffman code.
    Port of `gray_jpeg` in core/tests/pdf.rs, so qpdf can decode the DCT stream.
    """
    assert w % 8 == 0 and h % 8 == 0
    bits = (w // 8) * (h // 8) * 2
    data = bytearray((bits + 7) // 8)
    pad = len(data) * 8 - bits
    if pad:
        data[-1] |= (1 << pad) - 1
    out = bytearray(b"\xff\xd8\xff\xdb\x00\x43\x00" + b"\x01" * 64)
    out += b"\xff\xc0\x00\x0b\x08" + struct.pack(">HH", h, w) + b"\x01\x01\x11\x00"
    for class_id in (0x00, 0x10):
        out += bytes([0xFF, 0xC4, 0x00, 0x14, class_id, 0x01]) + bytes(15) + b"\x00"
    out += b"\xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00" + bytes(data) + b"\xff\xd9"
    return bytes(out)


def render(build) -> bytes:
    with PdfDocument() as doc:
        build(doc)
        return doc.render()


class TextTests(unittest.TestCase):
    def test_reports_native_version(self):
        self.assertRegex(native_version(), r"^\d+\.\d+\.\d+")

    def test_draws_text_including_non_ascii_latin1_as_pdf_2_0(self):
        pdf = render(lambda d: d.add_text("Hello from Python, café", Font.HELVETICA, 14))
        self.assertEqual(pdf[:8], b"%PDF-2.0")
        path = checked("text.pdf", pdf)
        self.assertIn("/F1 14 Tf", qdf(path))
        self.assertEqual(page_count(path), 1)

    def test_wraps_long_text_onto_further_pages(self):
        def build(d):
            for i in range(120):
                d.add_text(f"Line {i}: the quick brown fox jumps over the lazy dog.")

        self.assertGreaterEqual(page_count(checked("flow.pdf", render(build))), 2)

    def test_is_byte_identical_for_identical_input(self):
        make = lambda: render(lambda d: d.add_text("same", Font.COURIER, 10))
        self.assertEqual(make(), make())

    def test_renders_an_empty_document_as_valid_pdf(self):
        self.assertEqual(page_count(checked("empty.pdf", render(lambda d: None))), 1)

    def test_text_outside_the_latin1_range_still_renders(self):
        checked("text_unicode.pdf", render(lambda d: d.add_text("snowman \u2603 and kanji \u6f22")))


class FontTests(unittest.TestCase):
    def test_declares_and_uses_all_four_builtin_faces(self):
        def build(d):
            d.add_text("sans", Font.HELVETICA).add_text("sans bold", Font.HELVETICA_BOLD)
            d.add_text("mono", Font.COURIER).add_text("mono bold", Font.COURIER_BOLD)

        text = qdf(checked("fonts.pdf", render(build)))
        for base in ("Helvetica", "Helvetica-Bold", "Courier", "Courier-Bold"):
            self.assertIn(f"/BaseFont /{base}", text)
        for f in ("F1", "F2", "F3", "F4"):
            self.assertIn(f"/{f} 12 Tf", text)

    def test_plain_ints_work_as_font_codes(self):
        checked("font_int.pdf", render(lambda d: d.add_text("x", 2, 10)))

    def test_rejects_unknown_font_code_and_bad_sizes_with_the_native_message(self):
        with PdfDocument() as doc:
            with self.assertRaisesRegex(PdfError, "font") as cm:
                doc.add_text("x", 12)
            self.assertEqual(cm.exception.code, -3)
            for size in (0, -1, float("nan"), float("inf")):
                with self.subTest(size=size), self.assertRaises(PdfError) as cm:
                    doc.add_text("x", Font.HELVETICA, size)
                self.assertEqual(cm.exception.code, -3)

    def test_rejects_text_that_ctypes_would_truncate(self):
        with PdfDocument() as doc:
            with self.assertRaises(ValueError):
                doc.add_text("before\0after")
            with self.assertRaises(TypeError):
                doc.add_text(b"bytes")


FIXTURE_FONT = Path(__file__).resolve().parents[2] / "ffi" / "tests" / "fixtures" / "pdfgen-test.ttf"


def font_bytes() -> bytes:
    return FIXTURE_FONT.read_bytes()  # raises FileNotFoundError if the fixture is missing


def check_outside_test_output(pdf: bytes) -> str:
    """`qpdf --check`s the PDF in the OS temp dir (test-output/ is Arlington-validated, which cannot yet
    handle Type0 fonts), deletes it, and returns its decompressed text."""
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "custom_font.pdf"
        path.write_bytes(pdf)
        status, output = qpdf("--check", str(path))
        assert status == 0, f"qpdf --check exited {status}:\n{output}"
        return qdf(path)


class CustomFontTests(unittest.TestCase):
    def test_text_in_a_custom_font_renders_a_valid_type0_pdf(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            self.assertIsInstance(font, CustomFont)
            self.assertGreaterEqual(font.code, 12)
            doc.add_text("ABCD W i \u00c4 \u0416 \u4e2d \U0001f600", font, 14)
            text = check_outside_test_output(doc.render())
        self.assertIn("/Type0", text)

    def test_two_fonts_have_distinct_handles_and_both_render(self):
        with PdfDocument() as doc:
            a = doc.add_font(font_bytes())
            b = doc.add_font(bytearray(font_bytes()))
            self.assertNotEqual(a.code, b.code)
            doc.add_text("ABC", a).add_text("DEW", b)
            text = check_outside_test_output(doc.render())
        self.assertGreaterEqual(text.count("/Type0"), 2)

    def test_builtin_text_still_works_beside_a_custom_font(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            doc.add_text("built-in").add_text("AB", font).add_text("bold", Font.HELVETICA_BOLD)
            text = check_outside_test_output(doc.render())
        self.assertIn("/BaseFont /Helvetica", text)
        self.assertIn("/Type0", text)

    def test_a_handle_from_another_document_is_rejected_before_the_native_call(self):
        with PdfDocument() as one, PdfDocument() as two:
            font = one.add_font(font_bytes())
            with self.assertRaisesRegex(ValueError, "different document"):
                two.add_text("A", font)
            # The other document is untouched and its own handle still works.
            two.add_font(font_bytes())
            one.add_text("A", font)

    def test_a_handle_works_after_other_documents_exist(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            with PdfDocument() as other:
                other.add_text("x")
            doc.add_text("ABC", font)
            check_outside_test_output(doc.render())

    def test_invalid_and_empty_font_bytes_give_the_library_error(self):
        with PdfDocument() as doc:
            for data in (b"\x01" * 8, b""):
                with self.subTest(data=data), self.assertRaisesRegex(PdfError, "bad font") as cm:
                    doc.add_font(data)
                self.assertEqual(cm.exception.code, -4)

    def test_rejects_non_bytes_font_data(self):
        with PdfDocument() as doc, self.assertRaises(TypeError):
            doc.add_font("font.ttf")

    def test_use_after_close_behaves_like_other_calls(self):
        doc = PdfDocument()
        font = doc.add_font(font_bytes())
        doc.close()
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.add_text("A", font)
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.add_font(font_bytes())

    def test_a_font_handle_cannot_be_forged_or_retargeted(self):
        with PdfDocument() as one, PdfDocument() as two:
            font = one.add_font(font_bytes())
            two.add_font(font_bytes())
            with self.assertRaises(TypeError):
                CustomFont(object(), two, 4)
            with self.assertRaises(AttributeError):
                font.document = two
            with self.assertRaises(AttributeError):
                font.code = 4
            self.assertIs(font.document, one)
            # A bare integer taken from another document is rejected by the library, not mapped to this
            # document's own first font.
            with self.assertRaisesRegex(PdfError, "font code out of range"):
                two.add_text("A", font.code)


class TableTests(unittest.TestCase):
    @staticmethod
    def sample() -> PdfTable:
        return (
            PdfTable([120, 80, 80], 10)
            .set_header("Item", "Qty", "Price")
            .add_row("Widget", "4", "3.50")
            .add_row("Gadget", "12", "19.99")
        )

    def test_renders_header_cells_and_borders(self):
        def build(d):
            with self.sample() as t:
                d.add_table(t)

        text = qdf(checked("table.pdf", render(build)))
        for cell in ("Item", "Qty", "Price", "Widget", "Gadget", "19.99"):
            self.assertIn(cell, text)

    def test_wraps_long_cell_text_inside_its_column(self):
        def build(d):
            with PdfTable([60, 60], 10) as t:
                t.set_header("A", "B").add_row("a very long cell that has to wrap across several lines", "x")
                d.add_table(t)

        checked("table_wrap.pdf", render(build))

    def test_splits_a_long_table_across_pages_and_repeats_the_header(self):
        def build(d):
            with PdfTable([100, 100], 10) as t:
                t.set_header("HEADERCELL", "Value")
                for i in range(150):
                    t.add_row(f"row {i}", str(i))
                d.add_table(t)

        path = checked("table_pages.pdf", render(build))
        pages = page_count(path)
        self.assertGreaterEqual(pages, 2)
        self.assertEqual(qdf(path).count("HEADERCELL"), pages, "header repeats once per page")

    def test_copies_the_table_so_closing_it_afterwards_is_safe(self):
        t = self.sample()
        with PdfDocument() as doc:
            doc.add_table(t)
            t.close()
            t.close()
            checked("table_closed.pdf", doc.render())

    def test_rejects_bad_table_arguments(self):
        with self.assertRaises(PdfError) as cm:
            PdfTable([])
        self.assertEqual(cm.exception.code, -3)
        with self.assertRaises(PdfError):
            PdfTable([0], 10)
        with self.assertRaises(PdfError):
            PdfTable([100], -1)
        with PdfTable([50, 50]) as t:
            with self.assertRaises(TypeError):
                t.add_row("a", 1)
            t.add_row("a short row is fine")
            # A row with more cells than columns is only detected when the document is laid out.
            t.add_row("a", "b", "c")
            with PdfDocument() as doc:
                doc.add_table(t)
                with self.assertRaisesRegex(PdfError, "more cells than columns") as cm:
                    doc.render()
                self.assertEqual(cm.exception.code, -4)


class ImageTests(unittest.TestCase):
    def test_embeds_rgb_and_gray_raw_pixels_as_flate_image_xobjects(self):
        def build(d):
            d.add_raw_image(16, 16, 3, gradient(16, 16, 3), 100)
            d.add_raw_image(8, 8, 1, gradient(8, 8, 1), 50)

        text = qdf(checked("images.pdf", render(build)))
        self.assertIn("/Subtype /Image", text)
        self.assertIn("/ColorSpace /DeviceRGB", text)
        self.assertIn("/ColorSpace /DeviceGray", text)
        self.assertIn("/Width 16", text)

    def test_a_bytes_subclass_is_sent_with_its_real_length_not_its_len(self):
        class Lying(bytes):
            def __len__(self):
                return 100_000  # far past the 12 real bytes

        with PdfDocument() as doc:
            doc.add_raw_image(2, 2, 3, Lying(b"\x80" * 12), 50)
            self.assertTrue(doc.render().startswith(b"%PDF-2.0"))

    def test_embeds_a_jpeg_unchanged_and_qpdf_can_decode_it(self):
        jpeg = gray_jpeg(64, 32)
        path = checked("jpeg.pdf", render(lambda d: d.add_jpeg(jpeg, 128)))
        raw = path.read_bytes()
        self.assertIn(jpeg, raw, "jpeg bytes embedded verbatim")
        text = raw.decode("latin-1")
        self.assertIn("/Filter /DCTDecode", text)
        self.assertIn("/ColorSpace /DeviceGray", text)
        self.assertIn("/Width 64 /Height 32", text)

    def test_png_with_alpha_becomes_an_image_with_a_soft_mask(self):
        # 4x2 RGBA, alpha 40, 100, 160, 220 across each row.
        png = bytes.fromhex(
            "89504e470d0a1a0a0000000d49484452000000040000000208060000007fa87d630000002749444154789c63606038a161c37022a582e1c4822d0c27ee3030a4000552800229408194137700d5920eb1363860360000000049454e44ae426082"
        )
        path = checked("png.pdf", render(lambda d: d.add_png(png, 64)))
        text = path.read_bytes().decode("latin-1")
        self.assertIn("/Width 4 /Height 2", text)
        self.assertIn("/SMask", text)

    def test_accepts_bytearray_and_memoryview_as_well_as_bytes(self):
        checked("image_bytearray.pdf", render(lambda d: d.add_raw_image(4, 4, 1, bytearray(16), 40)))
        checked("image_memoryview.pdf", render(lambda d: d.add_raw_image(4, 4, 1, memoryview(bytes(16)), 40)))

    def test_rejects_invalid_images_with_the_native_message(self):
        with PdfDocument() as doc:
            with self.assertRaisesRegex(PdfError, "channels"):
                doc.add_raw_image(4, 4, 2, bytes(32), 40)
            with self.assertRaises(PdfError) as cm:
                doc.add_raw_image(4, 4, 3, bytes(5), 40)
            self.assertEqual(cm.exception.code, -4)
            with self.assertRaises(PdfError):
                doc.add_raw_image(4, 4, 1, bytes(16), 0)
            with self.assertRaises(PdfError):
                doc.add_jpeg(b"not a jpeg", 40)
            with self.assertRaises(PdfError) as cm:
                doc.add_png(b"not a png", 40)
            self.assertEqual(cm.exception.code, -4)
            with self.assertRaises(ValueError):
                doc.add_raw_image(-1, 4, 1, bytes(16), 40)
            with self.assertRaises(ValueError):
                doc.add_raw_image(2**32, 4, 1, bytes(16), 40)
            with self.assertRaises(TypeError):
                doc.add_raw_image(4, 4, 1, "pixels", 40)


SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">'
    '<rect x="10" y="5" width="30" height="20" fill="#f00" fill-opacity="0.5"/>'
    '<path d="M0 0 L100 50" stroke="blue"/><text x="5" y="45" font-size="8">Hi</text></svg>'
)


class SvgTests(unittest.TestCase):
    def test_draws_an_svg_as_vector_operators_not_an_image(self):
        path = checked("svg.pdf", render(lambda d: d.add_svg(SVG, 200)))
        text = qdf(path)
        # A 100 x 50 viewBox at 200 pt is 200 x 100 pt, clipped at the top margin (y 792 - 100).
        self.assertIn("50 692 200 100 re W n", text)
        self.assertIn("2 0 0 -2 50 792 cm", text)
        self.assertIn("1 0 0 rg", text)
        self.assertIn("0 0 1 RG", text)
        self.assertIn("0 0 m\n100 50 l\nB", text)  # an open path is filled (black by default) as well as stroked
        self.assertIn("(Hi) Tj", text)
        self.assertIn("/Type /ExtGState", text)
        self.assertNotIn("/Subtype /Image", text)
        self.assertEqual(page_count(path), 1)

    def test_accepts_str_bytes_bytearray_and_memoryview_alike(self):
        data = SVG.encode("utf-8")
        expected = render(lambda d: d.add_svg(SVG, 120))
        for value in (data, bytearray(data), memoryview(data)):
            self.assertEqual(render(lambda d: d.add_svg(value, 120)), expected, type(value).__name__)
        checked("svg_alike.pdf", expected)

    def test_a_str_is_sent_as_utf8(self):
        svg = '<svg viewBox="0 0 100 20"><text x="1" y="15" font-size="10">caf\u00e9 \u4e2d</text></svg>'
        text = qdf(checked("svg_utf8.pdf", render(lambda d: d.add_svg(svg, 100))))
        # WinAnsi: e-acute is the byte E9 (qdf is read as Latin-1, so U+00E9); a character outside it is `?`.
        self.assertIn("(caf\u00e9 ?) Tj", text)

    def test_a_bytes_subclass_is_sent_with_its_real_length(self):
        class Lying(bytes):
            def __len__(self):
                return 10_000_000

        with PdfDocument() as doc:
            doc.add_svg(Lying(SVG.encode()), 50)
            self.assertTrue(doc.render().startswith(b"%PDF-2.0"))

    def test_a_rejected_svg_raises_with_the_line_and_feature_and_changes_nothing(self):
        with PdfDocument() as doc:
            doc.add_text("kept", Font.HELVETICA, 12)
            before = doc.render()
            with self.assertRaises(PdfError) as cm:
                doc.add_svg('<svg viewBox="0 0 10 10">\n<pattern id="g"/></svg>', 100)
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("line 2", str(cm.exception))
            self.assertIn("pattern", str(cm.exception))
            with self.assertRaisesRegex(PdfError, "paint server"):
                doc.add_svg('<svg viewBox="0 0 10 10"><rect width="1" height="1" fill="url(x.svg#g)"/></svg>', 100)
            with self.assertRaisesRegex(PdfError, "DOCTYPE"):
                doc.add_svg('<!DOCTYPE svg [<!ENTITY x "y">]><svg viewBox="0 0 1 1"/>', 100)
            with self.assertRaisesRegex(PdfError, "UTF-8"):
                doc.add_svg(b'<svg viewBox="0 0 1 1"><text>\xff</text></svg>', 100)
            with self.assertRaisesRegex(PdfError, "bytes"):
                doc.add_svg(b" " * ((8 << 20) + 1), 100)
            self.assertEqual(doc.render(), before)

    def test_a_bad_width_raises_code_minus_3_and_bad_arguments_raise_the_python_error(self):
        with PdfDocument() as doc:
            for width in (0, -1, float("nan"), float("inf")):
                with self.assertRaises(PdfError) as cm:
                    doc.add_svg(SVG, width)
                self.assertEqual(cm.exception.code, -3, width)
                self.assertIn("svg width", str(cm.exception))
            with self.assertRaises(TypeError):
                doc.add_svg(12, 100)
            with self.assertRaises(TypeError):
                doc.add_svg(None, 100)
            with self.assertRaises(TypeError):
                doc.add_svg([SVG], 100)
            with self.assertRaises(UnicodeEncodeError):
                doc.add_svg("<svg viewBox='0 0 1 1'>\ud800</svg>", 100)

    def test_an_svg_block_can_be_a_link_and_a_bookmark_target(self):
        def build(d):
            d.add_bookmark("Figure", 1).add_anchor("fig").add_svg(SVG, 100).link_last_to_uri("https://example.com/f")
            d.add_text("see the figure").link_last_to_anchor("fig")

        text = qdf(checked("svg_links.pdf", render(build)))
        self.assertEqual(text.count("/Subtype /Link"), 2)
        self.assertIn("/URI (https://example.com/f)", text)
        self.assertIn("/Outlines", text)

    def test_blocks_stack_and_flow_to_new_pages_like_images(self):
        def build(d):
            for _ in range(5):
                d.add_svg('<svg viewBox="0 0 400 300"/>', 400)

        # 300 pt high and 8 pt apart: two to a page.
        self.assertEqual(page_count(checked("svg_flow.pdf", render(build))), 3)

    def test_is_byte_identical_for_identical_input(self):
        self.assertEqual(render(lambda d: d.add_svg(SVG, 90)), render(lambda d: d.add_svg(SVG, 90)))

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        with self.assertRaises(ValueError):
            doc.add_svg(SVG, 100)


class PageTests(unittest.TestCase):
    def test_starts_a_new_page_at_each_explicit_break(self):
        pdf = render(lambda d: d.add_text("page one").add_page_break().add_text("page two").add_page_break().add_text("page three"))
        self.assertEqual(page_count(checked("breaks.pdf", pdf)), 3)

    def test_builds_a_mixed_report_over_several_pages(self):
        jpeg = gray_jpeg(32, 32)

        def build(d):
            d.add_text("Quarterly report", Font.HELVETICA_BOLD, 20).add_text("Summary text.", Font.HELVETICA, 11)
            with PdfTable([140, 90, 90], 10) as t:
                t.set_header("Region", "Units", "Revenue")
                for i in range(60):
                    t.add_row(f"Region {i}", str(i * 3), f"{i * 12.5:.2f}")
                d.add_table(t)
            d.add_page_break().add_raw_image(16, 16, 3, gradient(16, 16, 3), 120).add_jpeg(jpeg, 80)
            d.add_text("x = 1", Font.COURIER, 9)

        path = checked("report.pdf", render(build))
        self.assertGreaterEqual(page_count(path), 3)
        text = qdf(path)
        self.assertIn("/BaseFont /Helvetica-Bold", text)
        self.assertIn("/Subtype /Image", text)

    def test_can_render_the_same_document_twice_with_identical_bytes(self):
        with PdfDocument() as doc:
            doc.add_text("twice")
            self.assertEqual(doc.render(), doc.render())

    def test_save_writes_the_same_bytes_as_render(self):
        with PdfDocument() as doc:
            doc.add_text("saved")
            doc.save(OUT / "saved.pdf")
            self.assertEqual((OUT / "saved.pdf").read_bytes(), doc.render())
        checked("saved_check.pdf", (OUT / "saved.pdf").read_bytes())

    def test_a_failed_save_keeps_the_existing_file_and_creates_none(self):
        good, fresh = OUT / "kept.pdf", OUT / "never_created.pdf"
        fresh.unlink(missing_ok=True)
        with PdfDocument() as doc:
            doc.add_text("kept")
            doc.save(good)
        before = good.read_bytes()
        for path in (good, fresh):
            with PdfDocument() as bad, PdfTable([50]) as table:
                table.add_row("a", "b")  # more cells than columns: fails when the document is laid out
                bad.add_table(table)
                with self.assertRaises(PdfError):
                    bad.save(path)
        self.assertEqual(good.read_bytes(), before)
        self.assertFalse(fresh.exists())


CEILINGS = {
    Limit.PAGES: 10000,
    Limit.CONTENT_BYTES: 268435456,
    Limit.COLUMNS: 256,
    Limit.FONTS: 64,
    Limit.FONT_FILE_BYTES: 16777216,
}


class LimitTests(unittest.TestCase):
    def test_ids_match_the_c_abi(self):
        self.assertEqual([int(l) for l in Limit], [0, 1, 2, 3, 4])

    def test_defaults_equal_the_ceilings(self):
        with PdfDocument() as doc:
            for limit, ceiling in CEILINGS.items():
                with self.subTest(limit=limit):
                    self.assertEqual(doc.get_limit(limit), ceiling)

    def test_set_then_get_round_trips_and_plain_ints_work(self):
        with PdfDocument() as doc:
            for limit, ceiling in CEILINGS.items():
                with self.subTest(limit=limit):
                    self.assertIs(doc.set_limit(limit, 3), doc)
                    self.assertEqual(doc.get_limit(limit), 3)
                    doc.set_limit(int(limit), 2)
                    self.assertEqual(doc.get_limit(int(limit)), 2)

    def test_raising_above_the_ceiling_or_zero_pages_keeps_the_old_value(self):
        with PdfDocument() as doc:
            doc.set_limit(Limit.PAGES, 5)
            for value in (CEILINGS[Limit.PAGES] + 1, 0):
                with self.subTest(value=value), self.assertRaises(PdfError) as cm:
                    doc.set_limit(Limit.PAGES, value)
                self.assertEqual(cm.exception.code, -3)
                self.assertEqual(doc.get_limit(Limit.PAGES), 5)
            for limit, ceiling in CEILINGS.items():
                with self.subTest(limit=limit), self.assertRaises(PdfError) as cm:
                    doc.set_limit(limit, ceiling + 1)
                self.assertEqual(cm.exception.code, -3)
            self.assertEqual(doc.get_limit(Limit.PAGES), 5)

    def test_unknown_limit_ids_are_rejected_by_the_library(self):
        with PdfDocument() as doc:
            for limit in (5, -1):
                with self.subTest(limit=limit):
                    with self.assertRaises(PdfError) as cm:
                        doc.set_limit(limit, 1)
                    self.assertEqual(cm.exception.code, -3)
                    with self.assertRaises(PdfError) as cm:
                        doc.get_limit(limit)
                    self.assertEqual(cm.exception.code, -3)

    def test_negative_and_non_integer_arguments_raise_before_the_native_call(self):
        with PdfDocument() as doc:
            for value in (-1, 2**64, 1.5, "1", None, True):
                with self.subTest(value=value), self.assertRaises(ValueError):
                    doc.set_limit(Limit.PAGES, value)
            for limit in (1.5, "0", None, True, 2**31):
                with self.subTest(limit=limit):
                    with self.assertRaises(ValueError):
                        doc.set_limit(limit, 1)
                    with self.assertRaises(ValueError):
                        doc.get_limit(limit)
            self.assertEqual(doc.get_limit(Limit.PAGES), CEILINGS[Limit.PAGES])

    def test_a_lowered_page_limit_fails_a_longer_render_and_allows_a_fitting_one(self):
        with PdfDocument() as two:
            two.set_limit(Limit.PAGES, 1)
            two.add_text("page one").add_page_break().add_text("page two")
            with self.assertRaises(PdfError) as cm:
                two.render()
            self.assertEqual(cm.exception.code, -4)
            with self.assertRaises(PdfError) as cm:
                two.save(OUT / "limit_exceeded.pdf")
            self.assertEqual(cm.exception.code, -4)
        self.assertFalse((OUT / "limit_exceeded.pdf").exists())
        with PdfDocument() as one:
            one.set_limit(Limit.PAGES, 1)
            one.add_text("only page")
            self.assertEqual(page_count(checked("limit_one_page.pdf", one.render())), 1)

    def test_a_lowered_column_limit_fails_a_wider_table(self):
        with PdfDocument() as doc, PdfTable([50, 50, 50]) as table:
            table.add_row("a", "b", "c")
            doc.add_table(table)
            doc.set_limit(Limit.COLUMNS, 3)  # the table's three columns fit exactly
            self.assertEqual(page_count(checked("limit_three_columns.pdf", doc.render())), 1)
            doc.set_limit(Limit.COLUMNS, 2)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            doc.set_limit(Limit.COLUMNS, 2)  # equal to the current value is allowed
            self.assertEqual(doc.get_limit(Limit.COLUMNS), 2)

    def test_zero_fonts_makes_add_font_fail_and_a_later_limit_must_fit_added_fonts(self):
        with PdfDocument() as doc:
            doc.set_limit(Limit.FONTS, 0)
            self.assertEqual(doc.get_limit(Limit.FONTS), 0)
            with self.assertRaises(PdfError) as cm:
                doc.add_font(font_bytes())
            self.assertEqual(cm.exception.code, -4)
        with PdfDocument() as doc:
            doc.add_font(font_bytes())
            doc.add_font(font_bytes())
            with self.assertRaises(PdfError) as cm:
                doc.set_limit(Limit.FONTS, 1)
            self.assertEqual(cm.exception.code, -3)
            self.assertEqual(doc.get_limit(Limit.FONTS), CEILINGS[Limit.FONTS])
            doc.set_limit(Limit.FONTS, 2)
            with self.assertRaises(PdfError) as cm:
                doc.add_font(font_bytes())
            self.assertEqual(cm.exception.code, -4)

    def test_a_small_font_file_limit_rejects_the_fixture_font(self):
        data = font_bytes()
        with PdfDocument() as doc:
            doc.set_limit(Limit.FONT_FILE_BYTES, len(data) - 1)
            with self.assertRaises(PdfError) as cm:
                doc.add_font(data)
            self.assertEqual(cm.exception.code, -4)
            doc.set_limit(Limit.FONT_FILE_BYTES, len(data))
            doc.add_font(data)
        with PdfDocument() as doc:
            doc.add_font(data)
            with self.assertRaises(PdfError) as cm:
                doc.set_limit(Limit.FONT_FILE_BYTES, len(data) - 1)  # an added font no longer fits
            self.assertEqual(cm.exception.code, -3)
            self.assertEqual(doc.get_limit(Limit.FONT_FILE_BYTES), CEILINGS[Limit.FONT_FILE_BYTES])

    def test_a_tiny_content_limit_fails_the_render_of_a_text_document(self):
        with PdfDocument() as doc:
            doc.add_text("some text")
            doc.set_limit(Limit.CONTENT_BYTES, 1)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            with self.assertRaises(PdfError) as cm:
                doc.save(OUT / "content_limit_exceeded.pdf")
            self.assertEqual(cm.exception.code, -4)
            doc.set_limit(Limit.CONTENT_BYTES, CEILINGS[Limit.CONTENT_BYTES])  # raising it again is allowed
            self.assertEqual(page_count(checked("content_limit_raised.pdf", doc.render())), 1)
        self.assertFalse((OUT / "content_limit_exceeded.pdf").exists())

    def test_the_content_limit_also_counts_font_files_when_they_are_added(self):
        data = font_bytes()
        with PdfDocument() as doc:
            doc.set_limit(Limit.CONTENT_BYTES, len(data) - 1)
            with self.assertRaises(PdfError) as cm:
                doc.add_font(data)
            self.assertEqual(cm.exception.code, -4)
        with PdfDocument() as doc:
            doc.add_font(data)
            with self.assertRaises(PdfError) as cm:
                doc.set_limit(Limit.CONTENT_BYTES, len(data) - 1)  # the added font file does not fit
            self.assertEqual(cm.exception.code, -3)
            self.assertEqual(doc.get_limit(Limit.CONTENT_BYTES), CEILINGS[Limit.CONTENT_BYTES])

    def test_the_size_bound_is_the_platform_size_t_maximum(self):
        top = (1 << (8 * ctypes.sizeof(ctypes.c_size_t))) - 1
        self.assertEqual(pdfgen._size_max(), top)
        self.assertEqual(pdfgen._size(top, "value"), top)
        with self.assertRaisesRegex(ValueError, f"from 0 to {top}$"):
            pdfgen._size(top + 1, "value")

    def test_the_size_check_and_its_message_use_the_bound_helper(self):
        # Stands in for a 32-bit size_t, where ctypes would truncate 2**32 + 5 to 5 instead of rejecting it.
        with mock.patch.object(pdfgen, "_size_max", return_value=2**32 - 1):
            self.assertEqual(pdfgen._size(2**32 - 1, "value"), 2**32 - 1)
            for value in (2**32, 2**32 + 5):
                with self.subTest(value=value), self.assertRaisesRegex(ValueError, "from 0 to 4294967295$"):
                    pdfgen._size(value, "value")
            with PdfDocument() as doc:
                with self.assertRaises(ValueError):
                    doc.set_limit(Limit.PAGES, 2**32 + 5)  # rejected, not truncated to 5
                self.assertEqual(doc.get_limit(Limit.PAGES), CEILINGS[Limit.PAGES])

    def test_closed_documents_raise(self):
        doc = PdfDocument()
        doc.close()
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.set_limit(Limit.PAGES, 1)
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.get_limit(Limit.PAGES)


class MetadataTests(unittest.TestCase):
    @staticmethod
    def pdf(doc: PdfDocument, name: str) -> bytes:
        doc.add_text("hello")
        pdf = doc.render()
        checked(name, pdf)
        return pdf

    def test_ids_match_the_c_abi(self):
        self.assertEqual([int(f) for f in MetadataField], list(range(9)))
        self.assertIs(pdfgen.MetadataField, MetadataField)
        self.assertIn("MetadataField", pdfgen.__all__)

    def test_every_field_is_written(self):
        with PdfDocument() as doc:
            for field, text in (
                (MetadataField.TITLE, "A title"),
                (MetadataField.AUTHOR, "An author"),
                (MetadataField.SUBJECT, "A subject"),
                (MetadataField.KEYWORDS, "a, b"),
                (MetadataField.CREATOR, "a creator"),
                (MetadataField.PRODUCER, "a producer"),
                (MetadataField.LANGUAGE, "en-GB"),
            ):
                self.assertIs(doc.set_metadata(field, text), doc)
            doc.set_metadata(MetadataField.CREATED, "2026-11-29T14:45:26+08:00")
            doc.set_metadata(int(MetadataField.MODIFIED), "2026-11-30T01:02:03Z")
            pdf = self.pdf(doc, "metadata_all.pdf")
        for needle in (
            b"<dc:title>", b"A title", b"An author", b"A subject", b"a, b", b"a creator", b"a producer",
            b"en-GB", b"/CreationDate (D:20261129144526+08'00)", b"/ModDate (D:20261130010203Z)", b"/Lang",
            b"/Metadata", b"<?xpacket",
        ):
            self.assertIn(needle, pdf)

    def test_clearing_with_none_and_empty_removes_everything(self):
        with PdfDocument() as doc:
            doc.set_metadata(MetadataField.TITLE, "T").set_metadata(MetadataField.LANGUAGE, "en")
            doc.set_created(datetime.datetime(2020, 1, 2, 3, 4, 5, tzinfo=datetime.timezone.utc))
            doc.set_metadata(MetadataField.TITLE, None)
            doc.set_metadata(MetadataField.LANGUAGE, "")
            doc.set_created(None)
            pdf = self.pdf(doc, "metadata_cleared.pdf")
        for needle in (b"/Metadata", b"<?xpacket", b"/Info", b"/Lang", b"CreationDate"):
            self.assertNotIn(needle, pdf)

    def test_rejected_values_keep_the_old_one(self):
        with PdfDocument() as doc:
            doc.set_metadata(MetadataField.TITLE, "Old title")
            doc.set_metadata(MetadataField.LANGUAGE, "en")
            for field, value in (
                (MetadataField.TITLE, "bad\x01control"),
                (MetadataField.LANGUAGE, "en_GB"),
                (MetadataField.CREATED, "yesterday"),
                (MetadataField.MODIFIED, "2026-11-29T14:45:26.5Z"),
                (99, "x"),
            ):
                with self.subTest(field=field, value=value), self.assertRaises(PdfError) as cm:
                    doc.set_metadata(field, value)
                self.assertEqual(cm.exception.code, -3)
                self.assertTrue(str(cm.exception))
            pdf = self.pdf(doc, "metadata_rejected.pdf")
        self.assertIn(b"Old title", pdf)
        self.assertIn(b"(en)", pdf)
        self.assertNotIn(b"CreationDate", pdf)

    def test_typed_dates(self):
        tz = datetime.timezone
        with PdfDocument() as doc:
            east = tz(datetime.timedelta(hours=8))
            self.assertIs(doc.set_created(datetime.datetime(2026, 11, 29, 14, 45, 26, 987654, tzinfo=east)), doc)
            self.assertIs(doc.set_modified(datetime.datetime(2026, 1, 2, 3, 4, 5, tzinfo=tz.utc)), doc)
            pdf = self.pdf(doc, "metadata_dates.pdf")
        self.assertIn(b"/CreationDate (D:20261129144526+08'00)", pdf)
        self.assertIn(b"/ModDate (D:20260102030405Z)", pdf)
        self.assertIn(b"2026-11-29T14:45:26+08:00", pdf)
        self.assertIn(b"2026-01-02T03:04:05Z", pdf)
        with PdfDocument() as doc:
            west = tz(-datetime.timedelta(hours=3, minutes=30))
            doc.set_modified(datetime.datetime(2026, 5, 6, 7, 8, 9, tzinfo=west))
            pdf = self.pdf(doc, "metadata_negative_offset.pdf")
        self.assertIn(b"/ModDate (D:20260506070809-03'30)", pdf)
        self.assertIn(b"2026-05-06T07:08:09-03:30", pdf)

    def test_date_argument_checks(self):
        utc = datetime.timezone.utc
        with PdfDocument() as doc:
            for setter in (doc.set_created, doc.set_modified):
                with self.assertRaisesRegex(ValueError, "timezone-aware"):
                    setter(datetime.datetime(2026, 1, 1))
                odd = datetime.timezone(datetime.timedelta(seconds=30))
                with self.assertRaises(ValueError):
                    setter(datetime.datetime(2026, 1, 1, tzinfo=odd))
                with self.assertRaises(TypeError):
                    setter("2026-01-01T00:00:00Z")
            with self.assertRaises(TypeError):
                doc.set_metadata(MetadataField.TITLE, 5)
            with self.assertRaises(ValueError):
                doc.set_metadata(MetadataField.TITLE, "a\0b")
            with self.assertRaises(ValueError):
                doc.set_metadata(2**31, "x")
            with self.assertRaises(ValueError):
                doc.set_metadata(True, "x")
            doc.set_created(datetime.datetime(1, 1, 1, tzinfo=utc))
            year1 = self.pdf(doc, "metadata_year1.pdf")
            self.assertIn(b"D:00010101000000Z", year1)
            self.assertIn(b"0001-01-01T00:00:00Z", year1)
            doc.set_created(None)
            pdf = self.pdf(doc, "metadata_arg_checks.pdf")
        self.assertNotIn(b"/Metadata", pdf)

    def test_text_limit_is_64_kib(self):
        with PdfDocument() as doc:
            doc.set_metadata(MetadataField.SUBJECT, "a" * 65536)
            with self.assertRaises(PdfError) as cm:
                doc.set_metadata(MetadataField.SUBJECT, "a" * 65537)
            self.assertEqual(cm.exception.code, -3)

    def test_non_latin_and_xml_special_characters_round_trip(self):
        title = "Tïtle 日本語 😀 & <b> \"q\" 'a'"
        with PdfDocument() as doc:
            doc.set_metadata(MetadataField.TITLE, title)
            pdf = self.pdf(doc, "metadata_unicode.pdf")
        self.assertIn("Tïtle 日本語 😀".encode("utf-8"), pdf)
        self.assertIn(b"&amp; &lt;b&gt;", pdf)
        self.assertNotIn(b"& <b>", pdf)

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        for call in (
            lambda: doc.set_metadata(MetadataField.TITLE, "x"),
            lambda: doc.set_created(datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)),
            lambda: doc.set_modified(None),
        ):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


class HeaderFooterTests(unittest.TestCase):
    @staticmethod
    def three_pages(doc: PdfDocument, name: str) -> str:
        doc.add_text("first").add_page_break().add_text("second").add_page_break().add_text("third")
        return qdf(checked(name, doc.render()))

    def test_ids_match_the_c_abi(self):
        self.assertEqual([int(s) for s in PageSlot], list(range(6)))
        self.assertEqual([int(b) for b in Band], [0, 1])
        self.assertEqual(PageSlot.FOOTER_RIGHT, 5)
        self.assertIs(pdfgen.PageSlot, PageSlot)
        self.assertIs(pdfgen.Band, Band)
        self.assertIn("PageSlot", pdfgen.__all__)
        self.assertIn("Band", pdfgen.__all__)

    def test_placeholders_style_and_numbering_are_rendered(self):
        with PdfDocument() as doc:
            self.assertIs(doc.set_page_text(PageSlot.HEADER_LEFT, "Report"), doc)
            doc.set_page_text(PageSlot.FOOTER_CENTER, "Page {page} of {pages} {{x}}")
            doc.set_page_text(int(PageSlot.FOOTER_RIGHT), "R")
            self.assertIs(doc.set_page_band_style(Band.FOOTER, Font.COURIER_BOLD, 11), doc)
            self.assertIs(doc.set_page_numbering(5, True), doc)
            text = self.three_pages(doc, "header_footer.pdf")
        # Page 1 is skipped but its number counts: the second page shows 6 of 7.
        self.assertNotIn("(Page 5 of 7", text)
        self.assertIn("/F4 11 Tf 248.00 30.00 Td (Page 6 of 7 {x}) Tj", text)
        self.assertIn("(Page 7 of 7 {x}) Tj", text)
        self.assertEqual(text.count("(Report) Tj"), 2)
        self.assertEqual(text.count("(R) Tj"), 2)
        self.assertIn("/F1 9 Tf 50.00 812.00 Td (Report) Tj", text)

    def test_defaults_number_from_one_and_decorate_every_page(self):
        with PdfDocument() as doc:
            doc.set_page_text(PageSlot.FOOTER_LEFT, "{page}/{pages}")
            doc.set_page_numbering(1, False)
            text = self.three_pages(doc, "header_footer_defaults.pdf")
        for page in ("1/3", "2/3", "3/3"):
            self.assertIn(f"({page}) Tj", text)

    def test_clearing_a_slot_with_none_and_empty(self):
        with PdfDocument() as doc:
            doc.set_page_text(PageSlot.HEADER_LEFT, "gone")
            doc.set_page_text(PageSlot.HEADER_RIGHT, "also gone")
            doc.set_page_text(PageSlot.HEADER_LEFT, None)
            doc.set_page_text(PageSlot.HEADER_RIGHT, "")
            text = self.three_pages(doc, "header_footer_cleared.pdf")
        self.assertNotIn("gone", text)

    def test_a_custom_font_can_style_a_band(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            doc.set_page_text(PageSlot.HEADER_CENTER, "AB")
            self.assertIs(doc.set_page_band_style(Band.HEADER, font, 10), doc)
            doc.add_text("first").add_page_break().add_text("second")
            # Type0 PDFs stay out of test-output/: the Arlington check cannot validate them yet.
            text = check_outside_test_output(doc.render())
        self.assertIn("/Type0", text)

    def test_a_font_of_another_document_is_rejected_before_the_native_call(self):
        with PdfDocument() as owner, PdfDocument() as other:
            font = owner.add_font(font_bytes())
            with self.assertRaisesRegex(ValueError, "different document"):
                other.set_page_band_style(Band.HEADER, font, 10)

    def test_rejected_values_raise_with_the_abi_error_code(self):
        with PdfDocument() as doc:
            doc.set_page_text(PageSlot.HEADER_LEFT, "Keep")
            doc.set_page_band_style(Band.HEADER, Font.COURIER, 12)
            doc.set_page_numbering(3, False)
            calls = (
                ("slot", lambda: doc.set_page_text(99, "x")),
                ("negative slot", lambda: doc.set_page_text(-1, "x")),
                ("bad placeholder", lambda: doc.set_page_text(PageSlot.HEADER_LEFT, "{bad}")),
                ("stray brace", lambda: doc.set_page_text(PageSlot.HEADER_LEFT, "a }")),
                ("control", lambda: doc.set_page_text(PageSlot.HEADER_LEFT, "a\x01b")),
                ("too long", lambda: doc.set_page_text(PageSlot.HEADER_LEFT, "a" * 1025)),
                ("band", lambda: doc.set_page_band_style(7, Font.HELVETICA, 9)),
                ("font", lambda: doc.set_page_band_style(Band.HEADER, 99, 9)),
                ("size 0", lambda: doc.set_page_band_style(Band.HEADER, Font.HELVETICA, 0)),
                ("size 20.5", lambda: doc.set_page_band_style(Band.HEADER, Font.HELVETICA, 20.5)),
                ("size NaN", lambda: doc.set_page_band_style(Band.HEADER, Font.HELVETICA, float("nan"))),
                ("first page number", lambda: doc.set_page_numbering(1_000_001, True)),
            )
            for name, call in calls:
                with self.subTest(name), self.assertRaises(PdfError) as cm:
                    call()
                self.assertEqual(cm.exception.code, -3)
                self.assertTrue(str(cm.exception))
            doc.set_page_text(PageSlot.HEADER_LEFT, "{page}")
            doc.set_page_text(PageSlot.HEADER_LEFT, "a" * 1024)
            doc.set_page_text(PageSlot.HEADER_LEFT, "Keep {page}")
            doc.set_page_band_style(Band.HEADER, Font.HELVETICA, 20)
            doc.set_page_band_style(Band.HEADER, Font.COURIER, 12)
            doc.set_page_numbering(1_000_000, False)
            doc.set_page_numbering(3, False)
            doc.add_text("body")
            text = qdf(checked("header_footer_rejected.pdf", doc.render()))
        # The values from before the rejected calls are the ones drawn.
        self.assertIn("/F3 12 Tf 50.00 812.00 Td (Keep 3) Tj", text)

    def test_overlapping_slots_fail_render_with_the_core_error_code(self):
        with PdfDocument() as doc:
            doc.set_page_text(PageSlot.HEADER_LEFT, "L" * 60)
            doc.set_page_text(PageSlot.HEADER_CENTER, "C" * 60)
            doc.add_text("body")
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)

    def test_argument_checks(self):
        with PdfDocument() as doc:
            with self.assertRaises(TypeError):
                doc.set_page_text(PageSlot.HEADER_LEFT, 5)
            with self.assertRaises(ValueError):
                doc.set_page_text(PageSlot.HEADER_LEFT, "a\0b")
            with self.assertRaises(ValueError):
                doc.set_page_text(2**31, "x")
            with self.assertRaises(ValueError):
                doc.set_page_text(True, "x")
            with self.assertRaises(ValueError):
                doc.set_page_band_style(True, Font.HELVETICA, 9)
            with self.assertRaises(ValueError):
                doc.set_page_band_style(Band.HEADER, 2**31, 9)
            with self.assertRaises(ValueError):
                doc.set_page_numbering(-1, False)
            with self.assertRaises(ValueError):
                doc.set_page_numbering(2**32, False)
            with self.assertRaises(ValueError):
                doc.set_page_numbering(True, False)

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        for call in (
            lambda: doc.set_page_text(PageSlot.HEADER_LEFT, "x"),
            lambda: doc.set_page_band_style(Band.HEADER, Font.HELVETICA, 9),
            lambda: doc.set_page_numbering(1, False),
        ):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


class PageSetupTests(unittest.TestCase):
    def assertMediaBox(self, text: str, width: int, height: int) -> None:
        # qdf spreads the array over several lines.
        self.assertRegex(text, rf"/MediaBox \[\s*0\s+0\s+{width}\s+{height}\s*\]")

    def test_us_letter_with_margins_sets_the_media_box_and_the_first_line(self):
        with PdfDocument() as doc:
            self.assertIs(doc.set_page(612, 792, 36, 50, 50, 72), doc)
            doc.add_text("body", Font.HELVETICA, 12)
            text = qdf(checked("page_setup_letter.pdf", doc.render()))
        self.assertMediaBox(text, 612, 792)
        self.assertNotRegex(text, r"/MediaBox \[\s*0\s+0\s+595")
        self.assertIn("/F1 12 Tf 72.00 744.00 Td (body) Tj", text)

    def test_rejected_values_raise_the_argument_error_and_keep_the_old_page(self):
        with PdfDocument() as doc:
            doc.set_page(612, 792, 36, 50, 50, 72)
            doc.add_text("body")
            before = doc.render()
            calls = (
                ("width 71", (71, 792, 36, 50, 50, 72)),
                ("height 14401", (612, 14401, 36, 50, 50, 72)),
                ("width NaN", (float("nan"), 792, 36, 50, 50, 72)),
                ("height infinity", (612, float("inf"), 36, 50, 50, 72)),
                ("margin top -1", (612, 792, -1, 50, 50, 72)),
                ("margin right NaN", (612, 792, 36, float("nan"), 50, 72)),
                ("margin bottom infinity", (612, 792, 36, 50, float("inf"), 72)),
                ("text area 35 wide", (612, 792, 36, 300, 50, 277)),
                ("text area 35 tall", (612, 792, 400, 50, 357, 72)),
            )
            for name, args in calls:
                with self.subTest(name), self.assertRaises(PdfError) as cm:
                    doc.set_page(*args)
                self.assertEqual(cm.exception.code, -3)
                self.assertIn("bad dimension", str(cm.exception))
                self.assertEqual(doc.render(), before)
            checked("page_setup_rejected.pdf", before)

    def test_the_smallest_text_area_is_accepted(self):
        with PdfDocument() as doc:
            doc.set_page(72, 72, 18, 18, 18, 18)
            doc.add_text("x")
            self.assertMediaBox(qdf(checked("page_setup_min.pdf", doc.render())), 72, 72)

    def test_setting_the_default_page_renders_the_same_bytes_as_never_setting_it(self):
        def build(d):
            d.add_text("body").add_page_break().add_text("second")

        untouched = render(build)
        with PdfDocument() as doc:
            doc.set_page(595, 842, 50, 50, 50, 50)
            build(doc)
            explicit = doc.render()
        self.assertEqual(explicit, untouched)
        self.assertMediaBox(qdf(checked("page_setup_default.pdf", untouched)), 595, 842)

    def test_each_margin_moves_its_own_edge_of_the_text_area(self):
        # Four different margins: a swapped argument changes the image's width, x or y.
        with PdfDocument() as doc:
            doc.set_page(612, 792, 36, 40, 60, 72)
            doc.add_raw_image(1, 1, 1, b"\x00", 10000)
            text = qdf(checked("page_setup_margins.pdf", doc.render()))
        # Text width 612 - 40 - 72 = 500 caps the image; y = 792 - 36 - 500.
        self.assertIn("500.00 0 0 500.00 72.00 256.00 cm", text)

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.set_page(612, 792, 36, 50, 50, 72)


class LinkBookmarkTests(unittest.TestCase):
    def test_links_anchors_and_bookmarks_are_rendered(self):
        with PdfDocument() as doc:
            self.assertIs(doc.add_text("Visit the site").link_last_to_uri("https://example.com/x"), doc)
            self.assertIs(doc.add_bookmark("Intro chapter", 1), doc)
            self.assertIs(doc.add_anchor("target"), doc)
            doc.add_text("Target text").add_page_break()
            doc.add_bookmark("Sub part", 2)
            self.assertIs(doc.add_text("Go back").link_last_to_anchor("target"), doc)
            text = qdf(checked("links_bookmarks.pdf", doc.render()))
        self.assertIn("/Subtype /Link", text)
        self.assertIn("https://example.com/x", text)
        self.assertIn("/Title (Intro chapter", text)
        self.assertIn("/Title (Sub part", text)
        self.assertIn("/Outlines", text)

    def test_a_document_without_them_renders_identically(self):
        with PdfDocument() as doc:
            doc.add_text("plain").add_page_break().add_text("text")
            before = doc.render()
            with self.assertRaises(PdfError):
                doc.link_last_to_uri("javascript:alert(1)")
            for level in (0, 9):
                with self.assertRaises(PdfError):
                    doc.add_bookmark("t", level)
            after = doc.render()
        self.assertEqual(after, before)
        for needle in (b"/Outlines", b"/Annots", b"/Subtype /Link"):
            self.assertNotIn(needle, before)

    def test_rejected_calls_raise_with_the_abi_error_code(self):
        with PdfDocument() as doc:
            with self.assertRaises(PdfError) as cm:
                doc.link_last_to_uri("https://example.com")  # no block yet
            self.assertEqual(cm.exception.code, -3)
            self.assertTrue(str(cm.exception))
            doc.add_text("x")
            with self.assertRaises(PdfError) as cm:
                doc.link_last_to_uri("javascript:alert(1)")
            self.assertEqual(cm.exception.code, -3)
            self.assertTrue(str(cm.exception))
            doc.link_last_to_uri("https://example.com")
            with self.assertRaises(PdfError) as cm:
                doc.link_last_to_anchor("a")  # second link on the same block
            self.assertEqual(cm.exception.code, -3)
            for level in (0, 9):
                with self.subTest(level=level), self.assertRaises(PdfError) as cm:
                    doc.add_bookmark("t", level)
                self.assertEqual(cm.exception.code, -3)
                self.assertTrue(str(cm.exception))

    def test_render_time_errors_use_the_core_error_code(self):
        with PdfDocument() as doc:
            doc.add_text("x").link_last_to_anchor("missing")
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
        with PdfDocument() as doc:
            doc.add_bookmark("Starts at two", 2).add_text("x")
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)

    def test_argument_checks(self):
        with PdfDocument() as doc:
            doc.add_text("x")
            for call in (
                lambda: doc.add_anchor(None),
                lambda: doc.add_bookmark(None, 1),
                lambda: doc.link_last_to_uri(None),
                lambda: doc.link_last_to_anchor(None),
            ):
                with self.assertRaises(TypeError):
                    call()
            with self.assertRaises(ValueError):
                doc.add_anchor("a\0b")
            with self.assertRaises(ValueError):
                doc.add_bookmark("t", True)
            with self.assertRaises(ValueError):
                doc.add_bookmark("t", 2**31)

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        for call in (
            lambda: doc.add_anchor("a"),
            lambda: doc.add_bookmark("t", 1),
            lambda: doc.link_last_to_uri("https://example.com"),
            lambda: doc.link_last_to_anchor("a"),
        ):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


PDFA_OUT = Path(__file__).resolve().parents[1] / "pdfa-output"


class PdfaTests(unittest.TestCase):
    """PDF/A files go to python/pdfa-output/, which CI validates with veraPDF. They stay out of test-output/:
    the Arlington check run over it has no model for an output intent or a CID font."""

    @classmethod
    def setUpClass(cls):
        shutil.rmtree(PDFA_OUT, ignore_errors=True)
        PDFA_OUT.mkdir(parents=True)

    def pdfa_doc(self):
        doc = PdfDocument()
        doc.set_pdfa(PdfaLevel.A4).set_metadata(MetadataField.LANGUAGE, "en-GB")
        doc.set_metadata(MetadataField.TITLE, "PDF/A from Python")
        doc.set_metadata(MetadataField.CREATED, "2026-11-29T14:45:26+08:00")
        return doc, doc.add_font(font_bytes())

    def test_renders_a_pdfa_file_with_xmp_an_output_intent_and_no_built_in_fonts(self):
        doc, font = self.pdfa_doc()
        with doc:
            doc.add_text("ABC DEA BCD", font, 14)
            table = PdfTable([100, 100], 10)
            table.set_header("AB", "CD").add_row("A", "B")
            with table:
                self.assertIs(doc.add_table(table, font), doc)
            doc.add_svg('<svg viewBox="0 0 10 10"><rect width="5" height="5" fill-opacity="0.5"/></svg>', 50)
            doc.set_page_text(PageSlot.FOOTER_CENTER, "ABC").set_page_band_style(Band.FOOTER, font, 9)
            pdf = doc.render()
            self.assertEqual(pdf, doc.render())
        text = pdf.decode("latin-1")
        self.assertIn("<pdfaid:part>4</pdfaid:part>", text)
        self.assertIn("<pdfaid:rev>2020</pdfaid:rev>", text)
        self.assertIn("/OutputIntents", text)
        self.assertIn("/Lang (en-GB)", text)
        self.assertNotIn("/BaseFont /Helvetica", text)
        self.assertNotIn("/CreationDate", text)
        path = PDFA_OUT / "python_pdfa.pdf"
        path.write_bytes(pdf)
        status, output = qpdf("--check", str(path))
        self.assertEqual(status, 0, output)

    def test_refuses_a_built_in_face_and_names_the_block(self):
        doc, font = self.pdfa_doc()
        with doc:
            doc.add_text("ABC", font, 12).add_text("built-in", Font.COURIER, 12)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("block 1 (text)", str(cm.exception))
        doc, font = self.pdfa_doc()
        with doc, PdfTable([100], 10) as table:
            table.add_row("A")
            doc.add_table(table)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertIn("block 0 (table)", str(cm.exception))
        # A character the font lacks is refused too: PDF/A forbids .notdef.
        doc, font = self.pdfa_doc()
        with doc:
            doc.add_text("ABC z", font, 12)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertIn("block 0 (text)", str(cm.exception))
            self.assertIn("U+007A", str(cm.exception))

    def test_other_levels_are_rejected_and_off_turns_it_back_off(self):
        doc, font = self.pdfa_doc()
        with doc:
            doc.add_text("ABC", font, 12)
            for bad in (2, -1, 3, 5):
                with self.assertRaises(PdfError) as cm:
                    doc.set_pdfa(bad)
                self.assertEqual(cm.exception.code, -3)
                self.assertIn("PDF/A level", str(cm.exception))
            self.assertIn(b"pdfaid", doc.render())
            doc.set_pdfa(PdfaLevel.OFF)
            plain = doc.render()
            self.assertNotIn(b"pdfaid", plain)
            self.assertNotIn(b"/OutputIntents", plain)
            for bad in ("4", 1.5, None, True, 2**31):
                with self.assertRaises((ValueError, TypeError), msg=repr(bad)):
                    doc.set_pdfa(bad)
        with self.assertRaises(ValueError):
            doc.set_pdfa(PdfaLevel.A4)

    def test_table_in_a_custom_font_checks_its_font(self):
        with PdfDocument() as one, PdfDocument() as two, PdfTable([100], 10) as table:
            font = one.add_font(font_bytes())
            table.set_header("AB").add_row("A")
            with self.assertRaises(ValueError):
                two.add_table(table, font)
            with self.assertRaises(PdfError) as cm:
                one.add_table(table, Font.HELVETICA)
            self.assertEqual(cm.exception.code, -3)
            self.assertIn("built-in", str(cm.exception))
            one.add_table(table, font)
            self.assertIn("/Type0", check_outside_test_output(one.render()))


PDFUA_OUT = Path(__file__).resolve().parents[1] / "pdfua-output"
PDFUA_SVG = '<svg viewBox="0 0 10 10"><rect width="5" height="5"/></svg>'


class PdfUaTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        shutil.rmtree(PDFUA_OUT, ignore_errors=True)
        PDFUA_OUT.mkdir(parents=True)

    def ua_doc(self):
        doc = PdfDocument()
        doc.set_pdfua(PdfUaLevel.UA2).set_metadata(MetadataField.LANGUAGE, "en-GB")
        doc.set_metadata(MetadataField.TITLE, "PDF/UA from Python")
        return doc, doc.add_font(font_bytes())

    def test_renders_a_tagged_file_that_qpdf_accepts(self):
        doc, font = self.ua_doc()
        with doc:
            self.assertIs(doc.add_text("ABC", font, 20).heading_last(1), doc)
            doc.add_text("DEA BCD", font, 12)
            self.assertIs(doc.add_svg(PDFUA_SVG, 50).alt_last("A square"), doc)
            self.assertIs(doc.add_svg(PDFUA_SVG, 50).artifact_last(), doc)
            pdf = doc.render()
        text = pdf.decode("latin-1")
        self.assertIn("/StructTreeRoot", text)
        self.assertIn("/Lang (en-GB)", text)
        path = PDFUA_OUT / "python_pdfua.pdf"
        path.write_bytes(pdf)
        status, output = qpdf("--check", str(path))
        self.assertEqual(status, 0, output)

    def test_render_refuses_and_names_the_block(self):
        doc, font = self.ua_doc()
        with doc:
            doc.add_text("ABC", font, 12).add_svg(PDFUA_SVG, 50)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("block 1 (", str(cm.exception))

    def test_roles_are_ignored_when_pdfua_is_off(self):
        with PdfDocument() as doc:
            doc.add_text("plain").heading_last(2)  # would skip level 1 under PDF/UA
            doc.add_svg(PDFUA_SVG, 50)
            doc.add_svg(PDFUA_SVG, 50).alt_last("x")
            doc.add_svg(PDFUA_SVG, 50).artifact_last()
            self.assertNotIn(b"/StructTreeRoot", doc.render())

    def test_set_pdfua_levels(self):
        with PdfDocument() as doc:
            for bad in (1, 3, -1):
                with self.assertRaises(PdfError) as cm:
                    doc.set_pdfua(bad)
                self.assertEqual(cm.exception.code, -3)
            for bad in ("2", 1.5, None, True, 2**31):
                with self.assertRaises((ValueError, TypeError), msg=repr(bad)):
                    doc.set_pdfua(bad)
            doc.add_text("x")
            doc.set_pdfua(PdfUaLevel.UA2).set_pdfua(PdfUaLevel.OFF)
            self.assertNotIn(b"/StructTreeRoot", doc.render())

    def test_role_errors(self):
        with PdfDocument() as doc:
            for call in (
                lambda: doc.heading_last(1),
                lambda: doc.alt_last("x"),
                doc.artifact_last,
            ):
                with self.assertRaises(PdfError) as cm:  # no block yet
                    call()
                self.assertEqual(cm.exception.code, -3)
                self.assertTrue(str(cm.exception))
            doc.add_text("t")
            for bad in (0, 7):
                with self.assertRaises(PdfError) as cm:
                    doc.heading_last(bad)
                self.assertEqual(cm.exception.code, -3)
            with self.assertRaises(PdfError):
                doc.alt_last("x")  # text block
            doc.heading_last(1)
            for call in (lambda: doc.heading_last(1), doc.artifact_last):
                with self.assertRaises(PdfError) as cm:  # double role
                    call()
                self.assertEqual(cm.exception.code, -3)
            doc.add_svg(PDFUA_SVG, 50)
            with self.assertRaises(PdfError):
                doc.heading_last(1)  # SVG block
            for bad in ("", "a" * 1025, "a\x01b"):
                with self.assertRaises(PdfError, msg=repr(bad)):
                    doc.alt_last(bad)
            doc.alt_last("ok")
            with self.assertRaises(PdfError):
                doc.alt_last("again")
            with self.assertRaises(PdfError):
                doc.artifact_last()

    def test_argument_checks_and_closed_document(self):
        with PdfDocument() as doc:
            doc.add_text("x")
            with self.assertRaises(TypeError):
                doc.alt_last(None)
            with self.assertRaises(ValueError):
                doc.alt_last("a\0b")
            for bad in ("1", None, True, 2**31):
                with self.assertRaises((ValueError, TypeError), msg=repr(bad)):
                    doc.heading_last(bad)
        for call in (
            lambda: doc.set_pdfua(PdfUaLevel.UA2),
            lambda: doc.heading_last(1),
            lambda: doc.alt_last("x"),
            doc.artifact_last,
        ):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


class LibraryPathTests(unittest.TestCase):
    """The default library path is used only for the real checkout layout <repo>/python/pdfgen."""

    def _import_in(self, package_dir: str) -> tuple[subprocess.CompletedProcess, str]:
        """Imports a copy of the package placed at `package_dir` under a scratch repo that has an ffi/Cargo.toml
        and, unless the caller removes it, a file where the checkout layout would look for the library."""
        with tempfile.TemporaryDirectory() as tmp:
            # Resolved: the subprocess builds the library path from Path(__file__).resolve(), so a symlinked
            # temp directory (macOS /tmp, a symlinked TMPDIR) would otherwise never match `planted` below.
            root = Path(tmp).resolve()
            dest = root / package_dir / "pdfgen"
            shutil.copytree(Path(_native.__file__).parent, dest, ignore=shutil.ignore_patterns("__pycache__"))
            (root / "ffi").mkdir()
            (root / "ffi" / "Cargo.toml").write_text('[package]\nname = "unrelated"\n')
            lib = root / "target" / "release"
            lib.mkdir(parents=True)
            (lib / f"{_native._PREFIX}pdfgen_ffi{_native._EXT}").write_bytes(b"not a library")
            env = {k: v for k, v in os.environ.items() if k != "PDFGEN_LIB"}
            env["PYTHONPATH"] = str(root / package_dir)
            planted = lib / f"{_native._PREFIX}pdfgen_ffi{_native._EXT}"
            r = subprocess.run([sys.executable, "-c", "import pdfgen"], env=env, capture_output=True, text=True, cwd=root)
            return r, str(planted)

    def test_a_copy_two_levels_below_an_unrelated_workspace_does_not_load_its_library(self):
        r, planted = self._import_in("vendor")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not in a source checkout", r.stderr)
        self.assertNotIn(planted, r.stderr)  # the planted file was never handed to dlopen

    def test_the_checkout_layout_still_selects_the_default_path(self):
        r, planted = self._import_in("python")
        self.assertNotEqual(r.returncode, 0)
        # The layout matched, so the default path was used and the loader was handed the planted file, the only
        # candidate. dlopen's OSError names that file; Windows reports a file that is not a library as WinError 193
        # ("%1 is not a valid Win32 application") without naming it.
        if sys.platform == "win32":
            self.assertIn("WinError 193", r.stderr)
        else:
            self.assertIn(planted, r.stderr)
        self.assertNotIn("not in a source checkout", r.stderr)


class LifecycleTests(unittest.TestCase):
    def test_closed_objects_raise_and_double_close_is_safe(self):
        doc = PdfDocument()
        doc.close()
        doc.close()
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.add_text("x")
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.render()
        t = PdfTable([10])
        t.close()
        with self.assertRaisesRegex(ValueError, "closed"):
            t.add_row("x")

    def test_with_block_closes_the_document(self):
        with PdfDocument() as doc:
            doc.add_text("scoped")
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.render()

    def test_rejects_a_non_table_and_non_string_text(self):
        with PdfDocument() as doc:
            with self.assertRaises(TypeError):
                doc.add_table({})
            with self.assertRaises(TypeError):
                doc.add_text(None)

    def test_a_closed_table_cannot_be_added(self):
        t = PdfTable([10])
        t.close()
        with PdfDocument() as doc, self.assertRaisesRegex(ValueError, "closed"):
            doc.add_table(t)

    def test_builds_many_independent_documents(self):
        for i in range(200):
            self.assertEqual(render(lambda d: d.add_text(f"doc {i}", Font.COURIER, 10))[:5], b"%PDF-")

    def test_error_messages_are_per_thread(self):
        results: list[str] = []

        def worker(code: int) -> None:
            with PdfDocument() as doc:
                try:
                    doc.add_text("x", code)
                except PdfError as e:
                    results.append(str(e))

        threads = [threading.Thread(target=worker, args=(100 + i,)) for i in range(8)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(results, ["font code out of range"] * 8)

    def test_many_documents_on_many_threads_render_valid_pdfs(self):
        pdfs: list[bytes] = []

        def worker(i: int) -> None:
            for j in range(25):
                pdfs.append(render(lambda d: d.add_text(f"thread {i} doc {j}")))

        threads = [threading.Thread(target=worker, args=(i,)) for i in range(8)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(len(pdfs), 200)
        self.assertTrue(all(re.match(rb"%PDF-2\.0", p) for p in pdfs))

    def test_copying_or_pickling_a_handle_owner_is_refused(self):
        import pickle

        with PdfDocument() as doc, PdfTable([10]) as table:
            for obj in (doc, table):
                with self.assertRaises(TypeError):
                    copy.copy(obj)
                with self.assertRaises(TypeError):
                    copy.deepcopy(obj)
                with self.assertRaises(TypeError):
                    pickle.dumps(obj)
            checked("copy_refused.pdf", doc.add_text("still usable").render())

    def test_close_during_a_render_on_another_thread_waits_for_it(self):
        # The worker renders in a loop and close() starts only after its first render succeeded, so later
        # renders are very likely in flight when close() runs; each must return a valid PDF or raise closed.
        text = "lorem ipsum dolor sit amet " * 20000
        for _ in range(5):
            doc = PdfDocument()
            doc.add_text(text)
            started = threading.Event()
            problems: list[object] = []

            def render_loop() -> None:
                first = True
                while True:
                    try:
                        pdf = doc.render()
                    except ValueError:  # closed: the only acceptable way to stop
                        return
                    except BaseException as e:
                        problems.append(e)
                        started.set()
                        return
                    if not pdf.startswith(b"%PDF-2.0"):
                        problems.append(pdf[:8])
                        started.set()
                        return
                    if first:
                        first = False
                        started.set()

            t = threading.Thread(target=render_loop)
            t.start()
            self.assertTrue(started.wait(60), "the first render never finished")
            doc.close()
            t.join()
            self.assertEqual(problems, [])

    def test_concurrent_close_calls_free_the_handle_once(self):
        doc = PdfDocument()
        threads = [threading.Thread(target=doc.close) for _ in range(8)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.render()


class ConcurrencyStressTests(unittest.TestCase):
    WORKERS = 8
    ITERATIONS = 25

    @staticmethod
    def build(doc: PdfDocument, i: int, j: int) -> None:
        tag = f"w{i}i{j}"
        doc.set_metadata(MetadataField.TITLE, f"Title {tag}").set_metadata(MetadataField.AUTHOR, f"Author {i}")
        doc.set_page_text(PageSlot.HEADER_LEFT, f"Header {tag}")
        doc.set_page_text(PageSlot.FOOTER_CENTER, "Page {page} of {pages}")
        doc.add_bookmark(f"Chapter {tag}", 1).add_anchor(f"a{tag}")
        doc.add_text(f"Heading {tag}", Font.HELVETICA_BOLD, 14 + (i % 5))
        doc.link_last_to_uri(f"https://example.com/{tag}")
        doc.add_text(f"Body {tag} " * (10 + j), Font.COURIER, 9 + (j % 4))
        with PdfTable([80, 120], 9 + (i % 3)) as table:
            table.set_header("Col A", f"Col {tag}")
            for r in range(1 + (j % 4)):
                table.add_row(f"r{r} {i}", f"cell {tag} {r}")
            doc.add_table(table)
        doc.add_page_break()
        doc.add_raw_image(4 + i, 4 + j, 3, gradient(4 + i, 4 + j, 3), 40 + i + j)
        doc.add_text(f"Back {tag}", Font.COURIER_BOLD, 11).link_last_to_anchor(f"a{tag}")

    def test_concurrent_generation_is_deterministic_isolated_and_valid(self):
        keys = [(i, j) for i in range(self.WORKERS) for j in range(self.ITERATIONS)]
        expected = {k: render(lambda d, k=k: self.build(d, *k)) for k in keys}
        self.assertGreater(len(set(expected.values())), len(keys) - 1)  # content differs per worker and iteration

        results: dict[tuple[int, int], bytes] = {}
        problems: list[str] = []
        barrier = threading.Barrier(self.WORKERS)

        def worker(i: int) -> None:
            try:
                barrier.wait(30)
                for j in range(self.ITERATIONS):
                    # A deliberate error that echoes a worker-unique token, in both a call and a render.
                    token = f"tok{i}x{j}x"
                    others = [f"tok{o}x{j}x" for o in range(self.WORKERS) if o != i]
                    with PdfDocument() as bad:
                        with self.assertRaises(PdfError) as cm:
                            bad.set_page_text(PageSlot.HEADER_LEFT, "{" + token + "}")
                        self.assertEqual(cm.exception.code, -3)
                        self.assertIn(token, str(cm.exception))
                        for other in others:
                            self.assertNotIn(other, str(cm.exception))
                        bad.add_text("x").link_last_to_anchor(token)
                        with self.assertRaises(PdfError) as cm:
                            bad.render()
                        self.assertEqual(cm.exception.code, -4)
                        self.assertIn(token, str(cm.exception))
                        for other in others:
                            self.assertNotIn(other, str(cm.exception))
                    # Closing documents here overlaps other workers' renders.
                    doc = PdfDocument()
                    try:
                        self.build(doc, i, j)
                        results[(i, j)] = doc.render()
                    finally:
                        doc.close()
            except BaseException as e:  # reported on the main thread
                problems.append(f"worker {i}: {e!r}")

        threads = [threading.Thread(target=worker, args=(i,)) for i in range(self.WORKERS)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(problems, [])
        self.assertEqual(len(results), len(keys))
        for k in keys:
            self.assertEqual(results[k], expected[k], f"worker {k[0]} iteration {k[1]} differs from sequential")

        with tempfile.TemporaryDirectory() as tmp:
            for i in range(self.WORKERS):
                path = Path(tmp) / f"stress{i}.pdf"
                path.write_bytes(results[(i, (i * 3) % self.ITERATIONS)])
                status, output = qpdf("--check", str(path))
                self.assertEqual(status, 0, output)


class AnnotationFormTests(unittest.TestCase):
    def test_annotated_blocks_and_a_form_render_and_pass_qpdf(self):
        with PdfDocument() as doc:
            doc.add_text("A marked paragraph.").link_last_to_uri("https://example.com/a")
            for kind in (AnnotKind.HIGHLIGHT, AnnotKind.UNDERLINE, AnnotKind.STRIKEOUT, AnnotKind.NOTE):
                self.assertIs(doc.annotate_last(kind, "comment"), doc)
            doc.add_raw_image(2, 2, 3, gradient(2, 2, 3), 40).annotate_last(3, "an image note")
            doc.add_text_field("full_name", "Ann", width=200, height=20, required=True, tooltip="Your name")
            doc.add_text_field("notes", "a\nb", width=300, height=60, multiline=True, read_only=True)
            self.assertIs(doc.add_checkbox("agree", checked=True, size=14), doc)
            doc.add_radio("size", "small", selected=False).add_radio("size", "large", selected=True)
            doc.add_dropdown("colour", ["red", "green", "blue"], selected=1, width=150)
            text = qdf(checked("annotations_form.pdf", doc.render()))
        for needle in ("/Subtype /Highlight", "/Subtype /Underline", "/Subtype /StrikeOut", "/Subtype /Text", "/AcroForm"):
            self.assertIn(needle, text)
        for name in ("full_name", "notes", "agree", "size", "colour"):
            self.assertIn(f"/T ({name})", text)
        self.assertIn("/TU (Your name)", text)
        self.assertEqual(text.count("/Subtype /Widget"), 6)
        self.assertIn("/V /large", text)

    def test_listbox_button_and_signature_render_and_pass_qpdf(self):
        with PdfDocument() as doc:
            doc.add_listbox("langs", ["en", "fr", "de"], selected=[0, 2], multi_select=True, tooltip="Languages")
            doc.add_listbox("one", ["a", "b"], selected=[1], width=150, height=60)
            doc.add_listbox("none", ["a", "b"])
            doc.add_push_button("go", "Send", ButtonAction.SUBMIT, "https://example.com/submit")
            doc.add_push_button("clear", "Clear", ButtonAction.RESET)
            doc.add_push_button("site", "Open", ButtonAction.URI, "https://example.com")
            doc.add_push_button("plain", "Nothing", tooltip="Does nothing")
            self.assertIs(doc.add_signature_field("sig", width=220, height=60, tooltip="Sign here"), doc)
            doc.add_signature_field("sig2")
            text = qdf(checked("listbox_button_sig.pdf", doc.render()))
        for name in ("langs", "one", "none", "go", "clear", "site", "plain", "sig", "sig2"):
            self.assertIn(f"/T ({name})", text)
        self.assertEqual(text.count("/Subtype /Widget"), 9)
        self.assertIn("/TU (Languages)", text)
        self.assertIn("/FT /Sig", text)

    def test_new_field_argument_errors(self):
        with PdfDocument() as doc:
            for call in (
                lambda: doc.add_push_button("b", "x", ButtonAction.NONE, "https://example.com"),
                lambda: doc.add_push_button("b", "x", ButtonAction.RESET, "https://example.com"),
                lambda: doc.add_push_button("b", "x", 9),
                lambda: doc.add_push_button("b", "x", width=0),
                lambda: doc.add_listbox("l", ["a"], selected=[-1]),
                lambda: doc.add_listbox("l", ["a"], height=float("nan")),
                lambda: doc.add_signature_field("s", width=-1),
            ):
                with self.assertRaises(PdfError) as cm:
                    call()
                self.assertEqual(cm.exception.code, -3)
            for action in (ButtonAction.SUBMIT, ButtonAction.URI):  # a missing target is a null argument
                with self.assertRaises(PdfError) as cm:
                    doc.add_push_button("b", "x", action)
                self.assertEqual(cm.exception.code, -1)
            for call in (
                lambda: doc.add_listbox("l", "abc"),
                lambda: doc.add_listbox("l", [1]),
                lambda: doc.add_push_button("b", None),
                lambda: doc.add_signature_field(None),
            ):
                with self.assertRaises(TypeError):
                    call()
            for call in (
                lambda: doc.add_listbox("l", ["a"], selected=[True]),
                lambda: doc.add_listbox("l", ["a"], selected=[2**31]),
                lambda: doc.add_push_button("b", "x", ButtonAction.NONE, "a\0b"),
            ):
                with self.assertRaises(ValueError):
                    call()
            # the multi-select flag belongs to list boxes only
            with doc._use() as h:
                rc = _native.doc_add_text_field(h, b"t", None, 200.0, 20.0, _native.FIELD_FLAG_MULTISELECT, None)
            self.assertEqual(rc, -3)
            self.assertNotIn(b"/AcroForm", doc.render())

    def test_listbox_rules_are_checked_by_render(self):
        with PdfDocument() as doc:
            doc.add_listbox("l", ["a", "b"], selected=[0, 1])  # several without multi_select
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)

    def test_a_document_without_them_is_unchanged_by_a_refused_call(self):
        with PdfDocument() as doc:
            doc.add_text("x")
            before = doc.render()
            with self.assertRaises(PdfError):
                doc.annotate_last(AnnotKind.HIGHLIGHT, "")
            with self.assertRaises(PdfError):
                doc.add_text_field("t", width=0)
            self.assertEqual(doc.render(), before)
        self.assertNotIn(b"/AcroForm", before)

    def test_annotation_refusals_use_the_arg_code_and_say_why(self):
        with PdfDocument() as doc:
            with self.assertRaisesRegex(PdfError, "bad annotation") as cm:
                doc.annotate_last(AnnotKind.NOTE, "n")  # no block
            self.assertEqual(cm.exception.code, -3)
            doc.add_raw_image(2, 2, 3, gradient(2, 2, 3), 40)
            with self.assertRaisesRegex(PdfError, "bad annotation") as cm:
                doc.annotate_last(AnnotKind.UNDERLINE, "n")  # markup on an image
            self.assertEqual(cm.exception.code, -3)
            doc.annotate_last(AnnotKind.NOTE, "n")
            with self.assertRaisesRegex(PdfError, "bad annotation"):
                doc.annotate_last(AnnotKind.NOTE, "again")
            doc.add_text("t")
            for kind, contents in ((4, "x"), (-1, "x"), (AnnotKind.NOTE, ""), (AnnotKind.NOTE, "x" * 4097)):
                with self.subTest(kind=kind, n=len(contents)), self.assertRaises(PdfError) as cm:
                    doc.annotate_last(kind, contents)
                self.assertEqual(cm.exception.code, -3)
            for call in (lambda: doc.annotate_last(AnnotKind.NOTE, None), lambda: doc.annotate_last("x", "y")):
                with self.assertRaises((TypeError, ValueError)):
                    call()
            with self.assertRaises(ValueError):
                doc.annotate_last(AnnotKind.NOTE, "a\0b")

    def test_field_arguments_are_checked_at_once(self):
        with PdfDocument() as doc:
            for bad in (0, -1, float("nan"), float("inf")):
                for call in (
                    lambda: doc.add_text_field("t", width=bad),
                    lambda: doc.add_text_field("t", height=bad),
                    lambda: doc.add_checkbox("c", size=bad),
                    lambda: doc.add_radio("g", "a", size=bad),
                    lambda: doc.add_dropdown("d", ["a"], width=bad),
                ):
                    with self.subTest(bad=bad), self.assertRaises(PdfError) as cm:
                        call()
                    self.assertEqual(cm.exception.code, -3)
            for sel in (-2, -(2**31)):
                with self.assertRaises(PdfError) as cm:
                    doc.add_dropdown("d", ["a"], selected=sel)
                self.assertEqual(cm.exception.code, -3)
            for call in (
                lambda: doc.add_text_field(None),
                lambda: doc.add_text_field("t", 5),
                lambda: doc.add_text_field("t", tooltip=b"x"),
                lambda: doc.add_checkbox(None),
                lambda: doc.add_radio("g", None),
                lambda: doc.add_dropdown("d", "abc"),
                lambda: doc.add_dropdown("d", [1]),
            ):
                with self.assertRaises(TypeError):
                    call()
            for call in (
                lambda: doc.add_text_field("a\0b"),
                lambda: doc.add_dropdown("d", ["a"], selected=2**31),
                lambda: doc.add_dropdown("d", ["a"], selected=True),
            ):
                with self.assertRaises(ValueError):
                    call()
            self.assertNotIn(b"/AcroForm", doc.render())

    def test_invalid_utf8_surrogates_and_closed_documents_raise(self):
        with PdfDocument() as doc:
            doc.add_text("x")
            with self.assertRaises(UnicodeEncodeError):
                doc.annotate_last(AnnotKind.NOTE, "\ud800")
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.add_checkbox("c")

    def test_form_rules_are_checked_by_render_with_the_block_message(self):
        def build(f):
            with PdfDocument() as doc:
                f(doc)
                with self.assertRaises(PdfError) as cm:
                    doc.render()
                self.assertEqual(cm.exception.code, -4)
                return str(cm.exception)

        msg = build(lambda d: d.add_text_field("a").add_checkbox("a"))
        self.assertIn("bad field", msg)
        self.assertIn("block 1", msg)
        self.assertIn('"a"', msg)
        self.assertIn("a.b", build(lambda d: d.add_text_field("a.b")))
        self.assertIn("single-line", build(lambda d: d.add_text_field("t", "a\nb")))
        self.assertIn("out of range", build(lambda d: d.add_dropdown("d", ["a"], selected=1)))
        self.assertIn("options", build(lambda d: d.add_dropdown("d", [])))
        self.assertIn("495", build(lambda d: d.add_text_field("t", width=500)))
        self.assertIn("selected", build(lambda d: d.add_radio("g", "a", selected=True).add_radio("g", "b", selected=True)))
        self.assertIn("twice", build(lambda d: d.add_radio("g", "a").add_radio("g", "a")))

    def test_form_modes_refuse_fields(self):
        with PdfDocument() as doc:
            doc.add_checkbox("c", tooltip="box")
            doc.set_pdfa(PdfaLevel.A4)
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("Helvetica", str(cm.exception))


HTML_PAGE = '<h1>Report</h1>\n<p>Hello world</p>\n<p><a href="https://example.com/x">Read more</a></p>'


class HtmlTests(unittest.TestCase):
    def test_a_page_renders_and_its_text_and_link_read_back(self):
        with PdfDocument() as doc:
            self.assertIs(doc.add_html(HTML_PAGE), doc)
            path = checked("html.pdf", doc.render())
            self.assertEqual(page_count(path), 1)
            text = qdf(path)
            for shown in ("(Report) Tj", "(Hello world) Tj", "(Read more) Tj", "/URI (https://example.com/x)"):
                self.assertIn(shown, text)
            self.assertNotIn("/Outlines", text)
            doc.add_html("<p>Second</p>")
            both = qdf(checked("html_two.pdf", doc.render()))
            self.assertLess(both.index("(Report) Tj"), both.index("(Second) Tj"))

    def test_str_bytes_bytearray_and_memoryview_give_the_same_page(self):
        expected = render(lambda d: d.add_html(HTML_PAGE))
        for value in (HTML_PAGE.encode(), bytearray(HTML_PAGE.encode()), memoryview(HTML_PAGE.encode())):
            self.assertEqual(render(lambda d: d.add_html(value)), expected, type(value).__name__)

    def test_bookmarks_add_an_outline_for_the_headings(self):
        text = qdf(checked("html_bookmarks.pdf", render(lambda d: d.add_html(HTML_PAGE, bookmarks=True))))
        self.assertIn("/Outlines", text)
        self.assertIn("/Title (Report)", text)
        plain = render(lambda d: d.add_html(HTML_PAGE))
        self.assertEqual(render(lambda d: d.add_html(HTML_PAGE, bookmarks=False)), plain)
        self.assertEqual(render(lambda d: d.add_html(HTML_PAGE, True)), render(lambda d: d.add_html(HTML_PAGE, bookmarks=True)))

    def test_an_error_names_the_line_and_the_feature_and_changes_nothing(self):
        cases = [
            ('<html lang="fr"><head><title>New</title></head><body>\n<h1>T</h1>\n<p style="float: left">x</p></body></html>', "line 3", "float"),
            ("<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>", "line 3", "script"),
            ("<h1>T</h1>\n<p>x <b>y</b> z</p>", "line 2", "split"),
            ("<p>ok</p>\n<p>unclosed", "line 2", "p"),
        ]
        with PdfDocument() as doc:
            doc.add_text("Existing").add_html("<p>kept</p>")
            before = doc.render()
            for page, line, what in cases:
                with self.subTest(page=page):
                    with self.assertRaises(PdfError) as cm:
                        doc.add_html(page, bookmarks=True)
                    self.assertEqual(cm.exception.code, -4)
                    for part in ("bad html", line, what):
                        self.assertIn(part, str(cm.exception))
                    self.assertEqual(doc.render(), before)
            with self.assertRaisesRegex(PdfError, "limit") as cm:
                doc.add_html(b" " * (16 * 1024 * 1024 + 1))
            self.assertEqual(cm.exception.code, -4)
            with self.assertRaises(PdfError) as cm:
                doc.add_html(b"<p>\xff</p>")
            self.assertEqual(cm.exception.code, -2)
            self.assertEqual(doc.render(), before)

    def test_bad_arguments_raise_the_python_error(self):
        with PdfDocument() as doc:
            for bad in (12, None, ["<p>x</p>"]):
                with self.assertRaises(TypeError):
                    doc.add_html(bad)
            with self.assertRaises(UnicodeEncodeError):
                doc.add_html("<p>\ud800</p>")
        with self.assertRaisesRegex(ValueError, "closed"):
            doc.add_html(HTML_PAGE)

    def test_name_font_makes_font_family_find_an_added_font_and_refuses_a_duplicate(self):
        with PdfDocument() as doc:
            regular = doc.add_font(font_bytes())
            bold = doc.add_font(font_bytes())
            self.assertIs(doc.name_font("Test", regular), doc)
            for name in ("test", "a,b", ""):
                with self.assertRaises(PdfError, msg=name) as cm:
                    doc.name_font(name, bold)
                self.assertEqual(cm.exception.code, -3)
                self.assertIn("bad font", str(cm.exception))
            doc.name_font("Test Bold", bold)
            doc.add_html('<p style="font-family: Test">ABC</p>\n<p style="font-family: Test Bold">ABC</p>')
            pdf = doc.render()
            self.assertIn("/Type0", check_outside_test_output(pdf))
            with self.assertRaises(PdfError) as cm:
                doc.add_html('<p>ok</p>\n<p style="font-family: Nowhere">x</p>')
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("line 2", str(cm.exception))
            self.assertIn("Nowhere", str(cm.exception))
            self.assertEqual(doc.render(), pdf)

    def test_name_font_checks_its_arguments(self):
        with PdfDocument() as one, PdfDocument() as two:
            font = one.add_font(font_bytes())
            with self.assertRaisesRegex(ValueError, "different document"):
                two.name_font("Test", font)
            with self.assertRaises(TypeError):
                one.name_font("Test", int(Font.HELVETICA))
            with self.assertRaises(TypeError):
                one.name_font(12, font)
            with self.assertRaises(ValueError):
                one.name_font("Te\0st", font)
        with self.assertRaisesRegex(ValueError, "closed"):
            one.name_font("Test", font)


class HostileStrTests(unittest.TestCase):
    """A `str` subclass can override `encode` and `__contains__`: the wrapper must not take its word for the bytes
    it sends or for what they contain. The native call is stubbed where a wrong length would read out of bounds."""

    class Lying(bytes):
        def __len__(self):
            return 1 << 30  # the real storage is a few bytes

    def test_a_str_subclass_is_sent_with_the_length_of_its_real_bytes(self):
        lying = self.Lying

        class Hostile(str):
            def encode(self, *args, **kwargs):
                return lying(b"x")

        for name, call, text in (
            ("doc_add_html", lambda d: d.add_html(Hostile("<p>hi</p>")), b"<p>hi</p>"),
            ("doc_add_svg", lambda d: d.add_svg(Hostile("<svg/>"), 10.0), b"<svg/>"),
        ):
            seen = []
            with mock.patch.object(_native, name, side_effect=lambda h, data, n, *rest: seen.append((type(data), data, n)) or 0):
                with PdfDocument() as doc:
                    call(doc)
            ((kind, data, n),) = seen
            self.assertIs(kind, bytes, name)
            self.assertEqual((data, n), (text, len(text)), name)

    def test_a_str_subclass_is_encoded_by_str_not_by_its_own_encode(self):
        class Hostile(str):
            def encode(self, *args, **kwargs):
                return b"<p>WRONG</p>"

        self.assertEqual(render(lambda d: d.add_html(Hostile("<p>right</p>"))), render(lambda d: d.add_html("<p>right</p>")))

        class OtherSvg(str):
            def encode(self, *args, **kwargs):
                return b'<svg viewBox="0 0 10 10"><rect width="9" height="9"/></svg>'

        self.assertEqual(render(lambda d: d.add_svg(OtherSvg(SVG), 50)), render(lambda d: d.add_svg(SVG, 50)))

    def test_the_nul_check_reads_the_bytes_that_are_sent_not_what_the_str_says_about_itself(self):
        class Hides(str):
            def __contains__(self, item):
                return False

        class Smuggles(str):
            def encode(self, *args, **kwargs):
                return b"a\0b"

        with PdfDocument() as doc, PdfTable([100.0]) as table:
            with self.assertRaisesRegex(ValueError, "NUL"):
                doc.add_text(Hides("a\0b"), Font.HELVETICA, 12)
            with self.assertRaisesRegex(ValueError, "NUL"):
                table.set_header(Hides("a\0b"))
        seen = []
        with mock.patch.object(_native, "doc_add_text", side_effect=lambda h, data, code, size: seen.append(data) or 0):
            with PdfDocument() as doc:
                doc.add_text(Smuggles("clean"), Font.HELVETICA, 12)
        self.assertEqual(seen, [b"clean"])


def confidential(doc: PdfDocument) -> PdfDocument:
    return doc.add_text("Quarterly figures: café", Font.HELVETICA, 12).add_text("Second paragraph", Font.COURIER, 10)


# The line of `qpdf --show-encryption` for each right a flag controls. Not in the table: "print high resolution"
# (needs PRINT and PRINT_HQ), "modify anything" (needs the four modify flags) and "extract for accessibility", which
# every file allows because PDF 2.0 requires bit 10, whatever ACCESSIBILITY says.
QPDF_RIGHTS = {
    Permission.PRINT: "print low resolution",
    Permission.MODIFY: "modify other",
    Permission.COPY: "extract for any purpose",
    Permission.ANNOTATE: "modify annotations",
    Permission.FILL_FORMS: "modify forms",
    Permission.ASSEMBLE: "modify document assembly",
}
SINGLE_FLAGS = (*QPDF_RIGHTS, Permission.ACCESSIBILITY, Permission.PRINT_HQ)


def qpdf_allows(flags: int) -> set[str]:
    """The permission lines of `qpdf --show-encryption` that read "allowed" for these flags."""
    flags = Permission(flags)
    allowed = {line for flag, line in QPDF_RIGHTS.items() if flag in flags}
    allowed.add("extract for accessibility")
    if Permission.PRINT in flags and Permission.PRINT_HQ in flags:  # qpdf's "high resolution" needs both bits
        allowed.add("print high resolution")
    if all(f in flags for f in (Permission.MODIFY, Permission.ANNOTATE, Permission.FILL_FORMS, Permission.ASSEMBLE)):
        allowed.add("modify anything")
    return allowed


class EncryptionTests(unittest.TestCase):
    """Encrypted files go to a scratch directory, not test-output/: the checks run over that directory have no
    password to give. What `render` writes once encryption is switched off again does go there."""

    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.scratch = Path(tmp.name)

    def render_to(self, name: str, doc: PdfDocument) -> Path:
        path = self.scratch / f"{name}.pdf"
        path.write_bytes(doc.render())
        return path

    def encrypted(self, name: str, *args, **kwargs) -> Path:
        """The file of a document with `set_encryption(*args, **kwargs)`."""
        with PdfDocument() as doc:
            confidential(doc).set_encryption(*args, **kwargs)
            return self.render_to(name, doc)

    def opens(self, path: Path, password: str | None = None) -> bool:
        """Whether `qpdf --check` opens the file; any other failure than a refused password fails the test."""
        given = [] if password is None else [f"--password={password}"]
        status, output = qpdf("--check", *given, str(path))
        if status != 0:
            self.assertIn("invalid password", output)
        return status == 0

    def show(self, path: Path, password: str | None = None) -> tuple[str, dict[str, str]]:
        """`qpdf --show-encryption`: its text, and its `key: value` and `key = value` lines as a dict."""
        given = [] if password is None else [f"--password={password}"]
        status, output = qpdf("--show-encryption", *given, str(path))
        self.assertEqual(status, 0, output)
        info = {}
        for line in output.splitlines():
            for separator in (": ", " = "):
                if separator in line:
                    key, value = line.split(separator, 1)
                    info[key] = value
                    break
        return output, info

    def allowed(self, path: Path, password: str | None = None) -> set[str]:
        _, info = self.show(path, password)
        return {key for key, value in info.items() if value == "allowed"}

    def test_the_user_and_the_owner_password_open_the_file_and_nothing_else_does(self):
        path = self.encrypted("both", "user pw", "owner pw")
        self.assertTrue(self.opens(path, "user pw"))
        self.assertTrue(self.opens(path, "owner pw"))
        for wrong in (None, "", "wrong", "user", "user pw ", "User pw", "owner", "owner pw!"):
            self.assertFalse(self.opens(path, wrong), repr(wrong))
        for password, who in (("user pw", "user"), ("owner pw", "owner")):
            text, info = self.show(path, password)
            self.assertIn(f"Supplied password is {who} password", text)
            self.assertEqual(info["R"], "6", text)
            for kind in ("stream", "string", "file"):
                self.assertEqual(info[f"{kind} encryption method"], "AESv3", text)

    def test_the_defaults_encrypt_with_the_user_password_alone_and_grant_every_right(self):
        with PdfDocument() as doc:
            self.assertIs(doc.set_encryption("only pw"), doc)
        path = self.encrypted("user_only", "only pw")
        self.assertTrue(self.opens(path, "only pw"))
        self.assertFalse(self.opens(path))
        self.assertFalse(self.opens(path, "other pw"))
        self.assertEqual(self.allowed(path, "only pw"), qpdf_allows(Permission.ALL))

    def test_none_and_the_empty_string_are_the_same_absent_password(self):
        for user in (None, ""):
            path = self.encrypted("empty_user", user, "owner pw", Permission.PRINT)
            self.assertTrue(self.opens(path), repr(user))
            self.assertTrue(self.opens(path, ""), repr(user))
            self.assertTrue(self.opens(path, "owner pw"), repr(user))
            self.assertFalse(self.opens(path, "wrong"), repr(user))
            text, _ = self.show(path)
            self.assertIn("Supplied password is user password", text)
            # The restrictions bind the reader who gave no password.
            self.assertEqual(self.allowed(path), qpdf_allows(Permission.PRINT))
        for owner in (None, ""):
            path = self.encrypted("empty_owner", "user pw", owner)
            self.assertTrue(self.opens(path, "user pw"), repr(owner))
            self.assertFalse(self.opens(path), repr(owner))
            self.assertFalse(self.opens(path, "wrong"), repr(owner))

    def test_a_subset_of_the_permissions_is_allowed_and_the_rest_is_not(self):
        path = self.encrypted("print_copy", "user pw", "owner pw", Permission.PRINT | Permission.COPY)
        # ACCESSIBILITY was not passed and is allowed all the same: PDF 2.0 requires its bit.
        self.assertEqual(
            self.allowed(path, "user pw"), {"print low resolution", "extract for any purpose", "extract for accessibility"}
        )

    def test_each_flag_controls_its_own_right_and_no_other(self):
        cases = [(f"{flag.name} alone", int(flag)) for flag in SINGLE_FLAGS]
        cases += [(f"all but {flag.name}", Permission.ALL ^ flag) for flag in SINGLE_FLAGS]
        cases += [("none", Permission(0)), ("print both ways", Permission.PRINT | Permission.PRINT_HQ)]
        for label, flags in cases:
            with self.subTest(label):
                path = self.encrypted("flags", "user pw", "owner pw", flags)
                self.assertEqual(self.allowed(path, "user pw"), qpdf_allows(flags))

    def test_the_accessibility_flag_changes_nothing(self):
        for bits in (0, 5, 90, 192, 223):
            seen = []
            for flags in (bits & ~32, bits | 32):
                path = self.encrypted("accessibility", "user pw", "owner pw", flags)
                _, info = self.show(path, "user pw")
                self.assertEqual(info["extract for accessibility"], "allowed", flags)
                seen.append((info["P"], {key for key, value in info.items() if value == "allowed"}))
            self.assertEqual(seen[0], seen[1], bits)

    def test_an_empty_user_password_with_unrestricted_permissions_is_refused(self):
        with PdfDocument() as doc:
            for user, owner in ((None, None), ("", ""), (None, ""), ("", None), (None, "owner pw"), ("", "owner pw")):
                # 223 is every right but ACCESSIBILITY, which no file can withhold: not restricted either.
                for permissions in (Permission.ALL, 255, Permission.ALL ^ Permission.ACCESSIBILITY):
                    with self.assertRaises(PdfError, msg=repr((user, owner, permissions))) as cm:
                        doc.set_encryption(user, owner, permissions)
                    self.assertEqual(cm.exception.code, -4)
                    self.assertIn("user password is empty", str(cm.exception))
            with self.assertRaises(PdfError) as cm:  # the defaults protect nothing
                doc.set_encryption()
            self.assertEqual(cm.exception.code, -4)
            self.assertNotIn(b"/Encrypt", doc.render())

    def test_restricted_permissions_need_an_owner_password_that_differs_from_the_user_password(self):
        restricted = (Permission.PRINT, Permission(0), 0, 254, Permission.ALL ^ Permission.COPY, Permission.ACCESSIBILITY)
        with PdfDocument() as doc:
            for user, owner in (("user pw", None), ("user pw", ""), ("user pw", "user pw"), (None, None), ("", ""), (None, ""), ("", None)):
                for permissions in restricted:
                    with self.assertRaises(PdfError, msg=repr((user, owner, permissions))) as cm:
                        doc.set_encryption(user, owner, permissions)
                    self.assertEqual(cm.exception.code, -4)
                    self.assertIn("owner password", str(cm.exception))
            self.assertNotIn(b"/Encrypt", doc.render())
            # Nothing is restricted, so there is nothing for an equal or missing owner password to defeat.
            for owner in (None, "", "user pw"):
                doc.set_encryption("user pw", owner, Permission.ALL)
                doc.set_encryption("user pw", owner, Permission.ALL ^ Permission.ACCESSIBILITY)
            self.assertIn(b"/Encrypt", doc.render())
            # An empty user password is valid with a different, non-empty owner password and restricted permissions.
            for user in (None, ""):
                for permissions in restricted:
                    doc.set_encryption(user, "owner pw", permissions)
            self.assertIn(b"/Encrypt", doc.render())

    def test_a_password_with_a_control_character_is_refused_by_the_native_layer(self):
        with PdfDocument() as doc:
            confidential(doc)
            for char in ("\t", "\n", "\x01", "\x1f", "\x7f", "\x80", "\x9f"):
                for user, owner in ((f"ab{char}cd", "owner pw"), ("user pw", f"ab{char}cd")):
                    with self.assertRaises(PdfError, msg=repr((user, owner))) as cm:
                        doc.set_encryption(user, owner)
                    self.assertEqual(cm.exception.code, -4)
                    self.assertIn("control character", str(cm.exception))
            self.assertNotIn(b"/Encrypt", doc.render())

    def test_a_lone_surrogate_in_a_password_is_rejected_before_the_native_call(self):
        with mock.patch.object(_native, "doc_set_encryption") as native:
            with PdfDocument() as doc:
                for user, owner in (("ab\ud800cd", "owner pw"), ("user pw", "ab\udfffcd"), ("\udc00", None)):
                    with self.assertRaises(UnicodeEncodeError, msg=repr((user, owner))):
                        doc.set_encryption(user, owner)
        native.assert_not_called()
        with PdfDocument() as doc:
            confidential(doc)
            with self.assertRaises(ValueError):  # UnicodeEncodeError is one, like the NUL error
                doc.set_encryption("ab\ud800cd", "owner pw")
            self.assertNotIn(b"/Encrypt", doc.render())

    def test_a_password_is_at_most_127_bytes_not_characters(self):
        with PdfDocument() as doc:
            for user, owner in (("a" * 128, "owner pw"), ("user pw", "a" * 128), ("é" * 64, "owner pw"), ("user pw", "é" * 64)):
                with self.assertRaises(PdfError, msg=repr((len(user), len(owner)))) as cm:
                    doc.set_encryption(user, owner)
                self.assertEqual(cm.exception.code, -3)
                self.assertIn("127", str(cm.exception))
        # 127 bytes open: 126 bytes in 63 characters and one more byte, and 127 characters.
        user, owner = "é" * 63 + "a", "b" * 127
        path = self.encrypted("longest", user, owner)
        self.assertTrue(self.opens(path, user))
        self.assertTrue(self.opens(path, owner))
        self.assertFalse(self.opens(path, user[:-1]))

    def test_permissions_outside_0_to_255_are_refused_by_the_native_layer(self):
        with PdfDocument() as doc:
            for bad in (256, -1, 1000, 2**31 - 1):
                with self.assertRaises(PdfError, msg=repr(bad)) as cm:
                    doc.set_encryption("user pw", "owner pw", bad)
                self.assertEqual(cm.exception.code, -3)
                self.assertIn("0 to 255", str(cm.exception))
            for bad in (1.5, "5", None, True, 2**31):
                with self.assertRaises((ValueError, TypeError), msg=repr(bad)):
                    doc.set_encryption("user pw", "owner pw", bad)
            self.assertNotIn(b"/Encrypt", doc.render())

    def test_a_password_that_is_not_text_is_a_type_error(self):
        with PdfDocument() as doc:
            for bad in (b"secret", bytearray(b"secret"), memoryview(b"secret"), 123, ["secret"]):
                with self.assertRaises(TypeError, msg=repr(bad)):
                    doc.set_encryption(bad, "owner pw")
                with self.assertRaises(TypeError, msg=repr(bad)):
                    doc.set_encryption("user pw", bad)

    def test_a_password_with_a_nul_is_rejected_before_the_native_call(self):
        with mock.patch.object(_native, "doc_set_encryption") as native:
            with PdfDocument() as doc:
                for user, owner in (("ab\0cd", "owner pw"), ("user pw", "ab\0cd"), ("\0", "owner pw"), ("user pw", "ab\0"), ("\0ab", None)):
                    with self.assertRaisesRegex(ValueError, "NUL", msg=repr((user, owner))):
                        doc.set_encryption(user, owner)
        native.assert_not_called()
        # The C string would have ended at the NUL and the file would open with "ab": nothing was applied.
        with PdfDocument() as doc:
            confidential(doc)
            with self.assertRaises(ValueError):
                doc.set_encryption("ab\0cd", "owner pw")
            self.assertNotIn(b"/Encrypt", doc.render())

    def test_a_refused_call_keeps_the_earlier_setting(self):
        refused = (
            (PdfError, lambda d: d.set_encryption("", "")),
            (PdfError, lambda d: d.set_encryption(None, "new owner")),  # empty user password, nothing restricted
            (PdfError, lambda d: d.set_encryption("new pw", "", Permission.COPY)),
            (PdfError, lambda d: d.set_encryption("new pw", "new pw", Permission.COPY)),  # owner equals user
            (PdfError, lambda d: d.set_encryption("a" * 128, "new owner")),
            (PdfError, lambda d: d.set_encryption("new pw", "new owner", 256)),
            (PdfError, lambda d: d.set_encryption("new\tpw", "new owner")),
            (ValueError, lambda d: d.set_encryption("new\0pw", "new owner")),
            (UnicodeEncodeError, lambda d: d.set_encryption("new\ud800pw", "new owner")),
            (TypeError, lambda d: d.set_encryption(b"new pw", "new owner")),
            (ValueError, lambda d: d.set_encryption("new pw", "new owner", 1.5)),
        )
        for i, (error, call) in enumerate(refused):
            with self.subTest(i), PdfDocument() as doc:
                confidential(doc).set_encryption("first pw", "first owner", Permission.PRINT)
                with self.assertRaises(error):
                    call(doc)
                path = self.render_to("kept", doc)
                self.assertTrue(self.opens(path, "first pw"))
                self.assertTrue(self.opens(path, "first owner"))
                self.assertFalse(self.opens(path, "new pw"))
                self.assertEqual(self.allowed(path, "first pw"), qpdf_allows(Permission.PRINT))

    def test_render_refuses_encryption_for_a_pdfa_document(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            doc.set_pdfa(PdfaLevel.A4).set_metadata(MetadataField.LANGUAGE, "en-GB")
            doc.set_metadata(MetadataField.TITLE, "PDF/A from Python")
            doc.set_metadata(MetadataField.CREATED, "2026-11-29T14:45:26+08:00")
            doc.add_text("ABC", font, 12)
            self.assertNotIn(b"/Encrypt", doc.render())  # valid before: the refusal below is the encryption's
            doc.set_encryption("user pw", "owner pw")  # accepted here, refused at render
            with self.assertRaises(PdfError) as cm:
                doc.render()
            self.assertEqual(cm.exception.code, -4)
            self.assertIn("PDF/A", str(cm.exception))
            doc.clear_encryption()
            self.assertIn(b"pdfaid", doc.render())

    def test_a_pdfua_document_is_encrypted_with_any_permissions(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            doc.set_pdfua(PdfUaLevel.UA2).set_metadata(MetadataField.LANGUAGE, "en-GB")
            doc.set_metadata(MetadataField.TITLE, "PDF/UA from Python")
            doc.add_text("ABC", font, 20).heading_last(1)
            for permissions in (Permission.ALL, Permission.ALL ^ Permission.ACCESSIBILITY, Permission.PRINT | Permission.COPY, Permission(0)):
                doc.set_encryption("user pw", "owner pw", permissions)
                path = self.render_to("ua", doc)
                self.assertTrue(self.opens(path, "user pw"), repr(permissions))
                self.assertTrue(self.opens(path, "owner pw"), repr(permissions))
                self.assertEqual(self.allowed(path, "user pw"), qpdf_allows(permissions), repr(permissions))
                self.assertIn("/StructTreeRoot", qdf(path, "user pw"), repr(permissions))  # still a tagged file

    def test_clear_encryption_switches_it_off_again(self):
        plain = render(confidential)
        with PdfDocument() as doc:
            confidential(doc).set_encryption("user pw", "owner pw", Permission.PRINT)
            self.assertIn(b"/Encrypt", doc.render())
            self.assertIs(doc.clear_encryption(), doc)
            off = doc.render()
            self.assertIs(doc.clear_encryption(), doc)  # again: nothing to switch off
            self.assertEqual(doc.render(), off)
            # It can be switched on again.
            doc.set_encryption("second pw")
            self.assertTrue(self.opens(self.render_to("again", doc), "second pw"))
        self.assertNotIn(b"/Encrypt", off)
        self.assertEqual(off, plain)  # exactly what a document that never set it renders
        path = checked("encryption_cleared.pdf", off)
        status, output = qpdf("--show-encryption", str(path))
        self.assertEqual(status, 0, output)
        self.assertIn("File is not encrypted", output)
        with PdfDocument() as never:
            self.assertIs(never.clear_encryption(), never)
            self.assertEqual(confidential(never).render(), plain)

    def test_a_non_ascii_password_opens_in_qpdf(self):
        path = self.encrypted("non_ascii", "café", "bürö")
        self.assertTrue(self.opens(path, "café"))
        self.assertTrue(self.opens(path, "bürö"))
        self.assertFalse(self.opens(path, "cafe"))
        self.assertFalse(self.opens(path, "CAFÉ"))
        self.assertFalse(self.opens(path, "buro"))

    def test_the_decrypted_file_has_the_page_text_of_the_plain_document(self):
        plain_path = self.scratch / "plain.pdf"
        plain_path.write_bytes(render(confidential))
        plain = qdf(plain_path)
        shown = lambda text: re.findall(r"\((.*)\) Tj", text)
        without_id = lambda text: "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("/ID "))
        self.assertEqual(shown(plain), ["Quarterly figures: café", "Second paragraph"])
        path = self.encrypted("roundtrip", "user pw", "owner pw", Permission.PRINT)
        for password in ("user pw", "owner pw"):
            decrypted = qdf(path, password)
            self.assertEqual(shown(decrypted), shown(plain), password)
            # Every string and stream comes back, not only the page text: the files differ in the /ID alone.
            self.assertEqual(without_id(decrypted), without_id(plain), password)

    def test_closed_document_raises(self):
        doc = PdfDocument()
        doc.close()
        for call in (lambda: doc.set_encryption("user pw"), doc.clear_encryption):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


class ReaderTests(unittest.TestCase):
    def test_a_new_document_reads_back_its_defaults(self):
        with PdfDocument() as doc:
            self.assertEqual(doc.get_page(), (595.0, 842.0, 50.0, 50.0, 50.0, 50.0))
            self.assertEqual(doc.get_page().margin_left, 50.0)
            for field in MetadataField:
                self.assertIsNone(doc.get_metadata(field), field)
            self.assertIsNone(doc.get_created())
            self.assertIsNone(doc.get_modified())
            for slot in PageSlot:
                self.assertIsNone(doc.get_page_text(slot), slot)
            for band in Band:
                style = doc.get_page_band_style(band)
                self.assertIs(style.font, Font.HELVETICA)
                self.assertEqual(style.size, 9.0)
            self.assertEqual(doc.get_page_numbering(), (1, False))
            self.assertIs(doc.get_pdfa(), PdfaLevel.OFF)
            self.assertIs(doc.get_pdfua(), PdfUaLevel.OFF)
            self.assertEqual(doc.get_encryption(), (False, Permission(0)))

    def test_metadata_round_trips_utf8_and_unset_differs_from_set(self):
        title = "Gr\u00fc\u00dfe \U0001f600 \U00020000\nline two"
        with PdfDocument() as doc:
            doc.set_metadata(MetadataField.TITLE, title).set_metadata(MetadataField.AUTHOR, "A")
            self.assertEqual(doc.get_metadata(MetadataField.TITLE), title)
            self.assertEqual(doc.get_metadata(MetadataField.AUTHOR), "A")
            self.assertIsNone(doc.get_metadata(MetadataField.SUBJECT))
            doc.set_metadata(MetadataField.TITLE, "")
            self.assertIsNone(doc.get_metadata(MetadataField.TITLE))
            self.assertEqual(doc.get_metadata(int(MetadataField.AUTHOR)), "A")

    def test_dates_keep_their_offset(self):
        east = datetime.timezone(datetime.timedelta(hours=8))
        west = datetime.timezone(datetime.timedelta(hours=-3, minutes=-30))
        created = datetime.datetime(2026, 11, 29, 14, 45, 26, tzinfo=east)
        modified = datetime.datetime(2025, 1, 2, 3, 4, 5, tzinfo=west)
        with PdfDocument() as doc:
            doc.set_created(created).set_modified(modified)
            self.assertEqual(doc.get_metadata(MetadataField.CREATED), "2026-11-29T14:45:26+08:00")
            got = doc.get_created()
            self.assertEqual(got, created)
            self.assertEqual(got.utcoffset(), datetime.timedelta(hours=8))
            self.assertEqual(doc.get_modified().utcoffset(), datetime.timedelta(hours=-3, minutes=-30))
            doc.set_created(datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc))
            self.assertEqual(doc.get_metadata(MetadataField.CREATED), "2026-01-01T00:00:00Z")
            self.assertEqual(doc.get_created().utcoffset(), datetime.timedelta(0))
            doc.set_created(None)
            self.assertIsNone(doc.get_created())

    def test_page_text_numbering_and_page_read_back_as_set(self):
        with PdfDocument() as doc:
            doc.set_page_text(PageSlot.HEADER_LEFT, "{{x}} {page} of {pages}")
            self.assertEqual(doc.get_page_text(PageSlot.HEADER_LEFT), "{{x}} {page} of {pages}")
            self.assertIsNone(doc.get_page_text(PageSlot.FOOTER_RIGHT))
            doc.set_page_text(PageSlot.HEADER_LEFT, None)
            self.assertIsNone(doc.get_page_text(PageSlot.HEADER_LEFT))
            doc.set_page_numbering(7, True)
            self.assertEqual(doc.get_page_numbering(), (7, True))
            doc.set_page(300, 400, 10, 20, 30, 40)
            self.assertEqual(doc.get_page(), PageSetup(300.0, 400.0, 10.0, 20.0, 30.0, 40.0))

    def test_band_style_returns_the_built_in_font_or_the_added_font_object(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            doc.set_page_band_style(Band.HEADER, Font.COURIER_BOLD, 14.5)
            doc.set_page_band_style(Band.FOOTER, font, 12)
            header = doc.get_page_band_style(Band.HEADER)
            self.assertIs(header.font, Font.COURIER_BOLD)
            self.assertEqual(header.size, 14.5)
            footer = doc.get_page_band_style(Band.FOOTER)
            self.assertIs(footer.font, font)
            self.assertEqual(footer.size, 12.0)
            doc.set_page_band_style(Band.FOOTER, footer.font, footer.size)
            code = font.code
            del font, footer
            again = doc.get_page_band_style(Band.FOOTER).font
            self.assertIsInstance(again, CustomFont)
            self.assertEqual(again.code, code)
            self.assertIs(again.document, doc)

    def test_pdfa_pdfua_and_encryption_read_back_without_passwords(self):
        with PdfDocument() as doc:
            doc.set_pdfa(PdfaLevel.A4).set_pdfua(PdfUaLevel.UA2)
            self.assertIs(doc.get_pdfa(), PdfaLevel.A4)
            self.assertIs(doc.get_pdfua(), PdfUaLevel.UA2)
            doc.set_encryption("user", "owner", Permission.PRINT | Permission.COPY)
            info = doc.get_encryption()
            self.assertTrue(info.enabled)
            self.assertEqual(info.permissions, Permission.PRINT | Permission.COPY)
            self.assertEqual(len(info), 2)  # no password in the result
            with self.assertRaises(PdfError):
                doc.set_encryption(None, None, Permission.PRINT)  # refused: keeps the earlier setting
            self.assertEqual(doc.get_encryption(), info)
            doc.clear_encryption()
            self.assertEqual(doc.get_encryption(), (False, Permission(0)))
            doc.set_pdfa(PdfaLevel.OFF)
            self.assertIs(doc.get_pdfa(), PdfaLevel.OFF)

    def test_font_names(self):
        with PdfDocument() as doc:
            font = doc.add_font(font_bytes())
            self.assertEqual(
                [doc.font_name(f) for f in Font],
                [
                    "Helvetica", "Helvetica-Bold", "Courier", "Courier-Bold",
                    "Helvetica-Oblique", "Helvetica-BoldOblique", "Courier-Oblique", "Courier-BoldOblique",
                    "Times-Roman", "Times-Bold", "Times-Italic", "Times-BoldItalic",
                ],
            )
            self.assertEqual(doc.font_name(2), "Courier")
            name = doc.font_name(font)
            self.assertRegex(name, r"^[A-Za-z0-9_-]{1,40}$")

    def test_text_width(self):
        with PdfDocument() as doc:
            self.assertAlmostEqual(doc.text_width("Hello"), 27.336, delta=0.001)
            self.assertAlmostEqual(doc.text_width("Hello", Font.HELVETICA, 12), 27.336, delta=0.001)
            self.assertEqual(doc.text_width(""), 0.0)
            question = doc.text_width("?")
            for text in ("\u20ac", "\u0416", "\U0001f600", "\n", "\t"):
                self.assertEqual(doc.text_width(text), question, repr(text))
            self.assertAlmostEqual(doc.text_width("\u00c6", Font.HELVETICA, 1000), 1000.0, delta=0.001)  # WinAnsi AE
            self.assertAlmostEqual(doc.text_width("??", Font.COURIER, 10), 12.0, delta=0.001)
            font = doc.add_font(font_bytes())
            # Fixture advances: A 600, B 650, C 700, W 1000; glyph 0 (no glyph) 500.
            self.assertAlmostEqual(doc.text_width("ABC", font, 10), 19.5, delta=0.001)
            self.assertAlmostEqual(doc.text_width("AZ", font, 10), 11.0, delta=0.001)
            self.assertAlmostEqual(doc.text_width("\u0416\u4e2d", font, 1000), 1800.0, delta=0.001)

    def test_error_paths(self):
        with PdfDocument() as doc, PdfDocument() as other:
            foreign = other.add_font(font_bytes())
            for call in (
                lambda: doc.get_metadata(99),
                lambda: doc.get_page_text(6),
                lambda: doc.get_page_band_style(2),
                lambda: doc.font_name(12),  # the first added-font code; none was added to this document
                lambda: doc.text_width("A", 99),
                lambda: doc.text_width("A", Font.HELVETICA, 0),
                lambda: doc.text_width("A", Font.HELVETICA, float("nan")),
            ):
                with self.assertRaises(PdfError) as cm:
                    call()
                self.assertEqual(cm.exception.code, -3)
            for call in (lambda: doc.font_name(foreign), lambda: doc.text_width("A", foreign, 10)):
                with self.assertRaisesRegex(ValueError, "different document"):
                    call()
            with self.assertRaises(ValueError):
                doc.text_width("a\0b")
        doc = PdfDocument()
        font = doc.add_font(font_bytes())
        doc.close()
        for call in (
            doc.get_page,
            doc.get_pdfa,
            doc.get_pdfua,
            doc.get_encryption,
            doc.get_page_numbering,
            doc.get_created,
            lambda: doc.get_metadata(MetadataField.TITLE),
            lambda: doc.get_page_text(PageSlot.HEADER_LEFT),
            lambda: doc.get_page_band_style(Band.HEADER),
            lambda: doc.font_name(font),
            lambda: doc.text_width("A"),
        ):
            with self.assertRaisesRegex(ValueError, "closed"):
                call()


if __name__ == "__main__":
    unittest.main()
