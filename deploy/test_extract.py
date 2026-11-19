#!/usr/bin/env python3
"""OCR and page coverage for deploy/extract.py.

Run directly, or `python3 deploy/test_extract.py --fixtures DIR` to write a
text textbook and a scanned PDF for the server tests.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EXTRACT = ROOT / "extract.py"
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
BULGARIAN = "Договорът за наем е подписан днес в София."
ENGLISH = "The rent is 500 leva."


def ratio(got, want):
    """1 when the strings match, down to 0. Spaces are collapsed first."""
    got, want = " ".join(got.split()), " ".join(want.split())
    if got == want:
        return 1.0
    if not want:
        return 1.0
    prev = list(range(len(want) + 1))
    for i, a in enumerate(got, start=1):
        cur = [i]
        for j, b in enumerate(want, start=1):
            cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (a != b)))
        prev = cur
    return 1 - prev[-1] / max(len(got), len(want))


def fonted(page):
    page.insert_font(fontname="dejavu", fontfile=FONT)


def scanned_doc(lines):
    """A PDF whose only content is images of `lines`, one page each."""
    import fitz

    out = fitz.open()
    for line in lines:
        src = fitz.open()
        page = src.new_page()
        fonted(page)
        # A text box, so a long line is not clipped at the page edge.
        page.insert_textbox(
            fitz.Rect(72, 140, page.rect.width - 72, 400),
            line,
            fontname="dejavu",
            fontsize=22,
        )
        pix = page.get_pixmap(dpi=220)
        img = out.new_page(width=page.rect.width, height=page.rect.height)
        img.insert_image(img.rect, pixmap=pix)
        src.close()
    return out


def textbook(path):
    """Forty pages of text and one large picture, well over the old 10 MB cap."""
    import fitz

    doc = fitz.open()
    noise = os.urandom(2100 * 2100 * 3)
    picture = fitz.Pixmap(fitz.csRGB, 2100, 2100, noise, False)
    for number in range(1, 41):
        page = doc.new_page()
        fonted(page)
        page.insert_text(
            (72, 80),
            (f"Глава {number}. {ENGLISH} страница {number}. " * 4).strip(),
            fontname="dejavu",
            fontsize=14,
        )
        if number == 1:
            page.insert_image(fitz.Rect(72, 160, 520, 560), pixmap=picture)
    doc.save(path)
    doc.close()


def mixed(path):
    """A text page, a scanned page, and a blank page."""
    import fitz

    doc = fitz.open()
    page = doc.new_page()
    fonted(page)
    page.insert_text(
        (72, 80),
        f"Глава 1. {ENGLISH} This page has a real text layer, long enough that it is not a scan.",
        fontname="dejavu",
        fontsize=16,
    )
    scan = scanned_doc([BULGARIAN])
    doc.insert_pdf(scan)
    doc.new_page()
    doc.save(path)
    doc.close()
    scan.close()


def numbered(path):
    """Ten pages of front matter, then a book that prints its own numbers in the footer."""
    import fitz

    doc = fitz.open()
    for number in range(1, 31):
        page = doc.new_page()
        fonted(page)
        page.insert_text((72, 80), f"{ENGLISH} A real text layer, long enough not to be a scan, on PDF page {number}.", fontname="dejavu", fontsize=12)
        if number > 10:
            page.insert_text((72, 800), f"{number - 10}     Chapter 1 • Rent", fontname="dejavu", fontsize=9)
    doc.save(path)
    doc.close()


def run_extract(path):
    proc = subprocess.run(
        [sys.executable, str(EXTRACT), str(path), "application/pdf", "ocr"],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise SystemExit(proc.stderr.strip() or "extract.py failed")
    return proc.stdout


def pages_of(text):
    found = {}
    current = None
    for line in text.splitlines():
        if line.startswith("[page ") and line.endswith("]"):
            current = line
            found[current] = []
            continue
        if current is not None:
            found[current].append(line)
    return {key: "\n".join(body).strip() for key, body in found.items()}


def check():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        mixed_path = tmp / "mixed.pdf"
        book_path = tmp / "book.pdf"
        mixed(mixed_path)
        textbook(book_path)
        assert book_path.stat().st_size > 10 * 1024 * 1024, book_path.stat().st_size

        read = pages_of(run_extract(mixed_path))
        assert any(k.startswith("[page 1]") and "ocr" not in k and "no text" not in k for k in read), read
        assert ENGLISH in read.get("[page 1]", ""), read
        ocr = read.get("[page 2: ocr]", "")
        score = ratio(ocr, BULGARIAN)
        if score < 0.95:
            raise SystemExit(f"Bulgarian OCR accuracy {score:.3f} on {ocr!r}")
        assert "[page 3: no text]" in read, read
        assert read["[page 3: no text]"] == ""

        book = run_extract(book_path)
        for number in range(1, 41):
            if f"[page {number}]" not in book:
                raise SystemExit(f"missing page {number}")
            if f"страница {number}" not in book:
                raise SystemExit(f"page {number} lost its sentence")
        # The picture sits on a page that already has a text layer, so it is not a silent gap.
        assert ": no text]" not in book

        numbered_path = tmp / "numbered.pdf"
        numbered(numbered_path)
        marks = [line for line in run_extract(numbered_path).splitlines() if line.startswith("[page ")]
        assert marks[0] == "[page 1]", marks
        assert marks[10] == "[page 11: p. 1]", marks
        assert marks[29] == "[page 30: p. 20]", marks
    print("extract.py: mixed PDF, OCR accuracy, 40-page textbook and printed page numbers ok")


def write_fixtures(directory):
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    textbook(directory / "textbook.pdf")
    scan = scanned_doc([BULGARIAN, ENGLISH])
    scan.new_page()
    scan.save(directory / "scan.pdf")
    scan.close()


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fixtures":
        write_fixtures(sys.argv[2])
    else:
        check()
