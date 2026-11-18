"""Checks that a PDF keeps every page, and that OCR is labelled when it is used.

Run from the repository root: python3 deploy/test_extract.py
"""

import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("extract", ROOT / "deploy" / "extract.py")
extract = importlib.util.module_from_spec(spec)
spec.loader.exec_module(extract)

FONT = next(
    (
        path
        for path in (
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        )
        if Path(path).is_file()
    ),
    None,
)
SAMPLE = "Договорът за наем е 500 лева."


class Classify(unittest.TestCase):
    def test_a_real_page_is_kept(self):
        body, ocr, empty = extract.classify_text(
            "This page has more than thirty letters of real text in it.",
            "ignored",
        )
        self.assertFalse(ocr)
        self.assertFalse(empty)
        self.assertIn("thirty", body)

    def test_a_short_heading_is_kept_when_ocr_finds_nothing(self):
        body, ocr, empty = extract.classify_text("Глава 3", "")
        self.assertEqual(body, "Глава 3")
        self.assertFalse(ocr)
        self.assertFalse(empty)

    def test_a_blank_page_is_empty(self):
        body, ocr, empty = extract.classify_text("   ", "")
        self.assertEqual(body, "")
        self.assertFalse(ocr)
        self.assertTrue(empty)

    def test_ocr_replaces_a_page_with_no_text_layer(self):
        body, ocr, empty = extract.classify_text("", "Сканиран ред от книгата")
        self.assertTrue(ocr)
        self.assertFalse(empty)
        self.assertIn("Сканиран", body)

    def test_markers_name_the_page_and_how_it_was_read(self):
        self.assertEqual(extract.unit_text("page", 4, "Здравей", ocr=True, empty=False), "[page 4: ocr]\nЗдравей")
        self.assertEqual(extract.unit_text("page", 7, "", ocr=False, empty=True), "[page 7: no text]")


class Pages(unittest.TestCase):
    def test_a_mixed_pdf_emits_every_page_and_labels_ocr(self):
        try:
            import fitz
        except ImportError:
            self.skipTest("pymupdf is not installed")
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mixed.pdf"
            doc = fitz.open()
            page = doc.new_page()
            page.insert_text((72, 100), "This page has a real text layer that should be kept exactly.")
            doc.new_page()
            doc.save(path)
            doc.close()
            events = []
            real_emit = extract.emit
            extract.emit = events.append
            try:
                extract.stream_pdf(
                    path,
                    render=lambda _index: b"png",
                    ocr=lambda _image: "Сканиран ред от книгата с достатъчно букви",
                    ocr_ready=True,
                )
            finally:
                extract.emit = real_emit
        units = [event for event in events if event["event"] == "unit"]
        done = events[-1]
        self.assertEqual(len(units), 2)
        self.assertIn("[page 1]", units[0]["text"])
        self.assertFalse(units[0]["ocr"])
        self.assertFalse(units[0]["empty"])
        self.assertIn("[page 2: ocr]", units[1]["text"])
        self.assertTrue(units[1]["ocr"])
        self.assertFalse(units[1]["empty"])
        self.assertEqual(done["empty_pages"], 0)
        self.assertEqual(done["ocr_pages"], 1)
        self.assertTrue(done["ocr_available"])

    def test_a_scan_without_ocr_is_not_silently_dropped(self):
        try:
            import fitz
        except ImportError:
            self.skipTest("pymupdf is not installed")
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "scan.pdf"
            doc = fitz.open()
            doc.new_page()
            doc.save(path)
            doc.close()
            events = []
            real_emit = extract.emit
            extract.emit = events.append
            try:
                extract.stream_pdf(path, render=lambda _index: None, ocr=lambda _image: "", ocr_ready=False)
            finally:
                extract.emit = real_emit
        units = [event for event in events if event["event"] == "unit"]
        self.assertEqual(units[0]["text"], "[page 1: no text]")
        self.assertTrue(units[0]["empty"])
        self.assertFalse(events[-1]["ocr_available"])


class Accuracy(unittest.TestCase):
    def test_clean_bulgarian_print_is_read_back(self):
        if shutil.which("tesseract") is None or FONT is None:
            self.skipTest("tesseract or a Cyrillic font is not installed")
        try:
            import fitz
        except ImportError:
            self.skipTest("pymupdf is not installed")
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            drawn = fitz.open()
            page = drawn.new_page(width=600, height=200)
            page.insert_font(fontname="dejavu", fontfile=FONT)
            page.insert_text((36, 110), SAMPLE, fontname="dejavu", fontsize=28)
            pix = page.get_pixmap(dpi=300, alpha=False)
            image = tmp / "page.png"
            pix.save(image)
            drawn.close()
            scanned = fitz.open()
            sheet = scanned.new_page(width=600, height=200)
            sheet.insert_image(sheet.rect, filename=str(image))
            path = tmp / "scan.pdf"
            scanned.save(path)
            scanned.close()
            events = []
            real_emit = extract.emit
            extract.emit = events.append
            try:
                extract.stream_pdf(path)
            finally:
                extract.emit = real_emit
        units = [event for event in events if event["event"] == "unit"]
        self.assertTrue(units, events)
        got = units[0]["text"]
        self.assertIn(": ocr", got.splitlines()[0])
        body = "\n".join(got.splitlines()[1:])
        self.assertGreaterEqual(accuracy(SAMPLE, body), 0.95, body)


def accuracy(expected, got):
    expected = "".join(expected.split())
    got = "".join(ch for ch in got if not ch.isspace())
    if not expected:
        return 1.0
    return 1 - levenshtein(expected, got) / len(expected)


def levenshtein(left, right):
    if left == right:
        return 0
    previous = list(range(len(right) + 1))
    for i, a in enumerate(left, start=1):
        current = [i]
        for j, b in enumerate(right, start=1):
            current.append(min(current[j - 1] + 1, previous[j] + 1, previous[j - 1] + (a != b)))
        previous = current
    return previous[-1]


if __name__ == "__main__":
    unittest.main()
