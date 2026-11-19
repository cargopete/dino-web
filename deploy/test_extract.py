#!/usr/bin/env python3
"""OCR and page coverage for deploy/extract.py.

Run directly, or `python3 deploy/test_extract.py --fixtures DIR` to write a
text textbook and a scanned PDF for the server tests.
"""

import os
import re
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


DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
PPTX = "application/vnd.openxmlformats-officedocument.presentationml.presentation"


def structured_pdf(path):
    """Bookmarks, a running footer with the page number, and a ruled table."""
    import fitz

    doc = fitz.open()
    for number in range(1, 7):
        page = doc.new_page()
        fonted(page)
        title = "Chapter 1 Rent" if number == 1 else "1.2 Deposits" if number == 4 else ""
        if title:
            page.insert_text((72, 70), title, fontname="dejavu", fontsize=18)
        page.insert_text((72, 110), f"{ENGLISH} Body text of page {number}, long enough to keep.", fontname="dejavu", fontsize=11)
        page.insert_text((72, 810), f"{number}     Chapter 1 • Rent", fontname="dejavu", fontsize=9)
        if number == 4:
            page.insert_text((72, 300), "Figure 1.1 Monthly rent in Sofia", fontname="dejavu", fontsize=9)
            for row in range(3):
                for col in range(2):
                    rect = fitz.Rect(72 + col * 150, 200 + row * 24, 222 + col * 150, 224 + row * 24)
                    page.draw_rect(rect, color=(0, 0, 0), width=0.8)
                    text = [["Month", "Rent"], ["May", "500"], ["June", "520"]][row][col]
                    page.insert_text((rect.x0 + 4, rect.y1 - 7), text, fontname="dejavu", fontsize=10)
    doc.set_toc([[1, "Chapter 1 Rent", 1], [2, "1.2 Deposits", 4]])
    doc.save(path)
    doc.close()


def structured_docx(path):
    from docx import Document

    doc = Document()
    doc.add_heading("Lease", level=1)
    doc.add_paragraph("The terms follow.")
    table = doc.add_table(rows=2, cols=2)
    for r, row in enumerate([["Month", "Rent"], ["May", "500"]]):
        for c, text in enumerate(row):
            table.cell(r, c).text = text
    doc.add_heading("Deposit", level=1)
    doc.add_paragraph("One month's rent.")
    doc.save(path)


def structured_pptx(path):
    from pptx import Presentation
    from pptx.chart.data import CategoryChartData
    from pptx.enum.chart import XL_CHART_TYPE
    from pptx.util import Inches

    prs = Presentation()
    slide = prs.slides.add_slide(prs.slide_layouts[5])
    slide.shapes.title.text = "Rent in 2027"
    group = slide.shapes.add_group_shape()
    group.shapes.add_textbox(Inches(1), Inches(2), Inches(3), Inches(1)).text_frame.text = "Grouped note"
    table = slide.shapes.add_table(2, 2, Inches(1), Inches(3), Inches(4), Inches(1)).table
    for r, row in enumerate([["Month", "Rent"], ["May", "500"]]):
        for c, text in enumerate(row):
            table.cell(r, c).text = text
    data = CategoryChartData()
    data.categories = ["Q1", "Q2"]
    data.add_series("Rent", (500, 520))
    slide.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(5), Inches(2), Inches(4), Inches(3), data)
    prs.save(path)


def check_photo(tmp):
    """A photo of a handout is OCR'd as one page."""
    import fitz

    page = fitz.open().new_page()
    fonted(page)
    page.insert_textbox(fitz.Rect(72, 140, page.rect.width - 72, 400), BULGARIAN, fontname="dejavu", fontsize=22)
    path = tmp / "handout.png"
    page.get_pixmap(dpi=200).save(str(path))
    read = pages_of(run_extract(path, "image/png"))
    score = ratio(read.get("[page 1: ocr]", ""), BULGARIAN)
    if score < 0.95:
        raise SystemExit(f"photo OCR accuracy {score:.3f} on {read!r}")


def check_structure(tmp):
    pdf_path, docx_path, pptx_path = tmp / "structured.pdf", tmp / "structured.docx", tmp / "structured.pptx"
    structured_pdf(pdf_path)
    structured_docx(docx_path)
    structured_pptx(pptx_path)

    text = run_extract(pdf_path)
    assert "# Chapter 1 Rent" in text, text
    assert "## 1.2 Deposits" in text, text
    assert "• Rent" not in text, "the running footer was kept"
    assert "[figure] Figure 1.1 Monthly rent" in text, text
    assert "|Month|Rent|\n|---|---|\n|May|500|" in text, text
    assert len(re.findall(r"\bMonth\b", text)) == 1, text

    text = run_extract(docx_path, DOCX, ocr=False)
    lines = text.splitlines()
    table = next(i for i, line in enumerate(lines) if "Month" in line)
    assert lines.index("## Deposit") > table > lines.index("## Lease"), text
    assert lines[table] == "| Month | Rent |", text

    text = run_extract(pptx_path, PPTX, ocr=False)
    assert "## Rent in 2027" in text, text
    assert "Grouped note" in text, text
    assert "| Month | Rent |" in text, text
    assert "| Q2 | 520 |" in text, text


def looked_pdf(path):
    """A page of prose, a page with a chart, and a page with a fraction drawn as a line."""
    import fitz

    doc = fitz.open()
    for number in range(1, 4):
        page = doc.new_page()
        fonted(page)
        page.insert_text((72, 80), f"{ENGLISH} Prose on page {number}, long enough to be a real text layer.", fontname="dejavu", fontsize=11)
        if number == 2:
            chart = fitz.Pixmap(fitz.csRGB, 400, 300, bytes(400 * 300 * 3), False)
            page.insert_image(fitz.Rect(72, 120, 472, 420), pixmap=chart)
        if number == 3:
            for x in (100, 200):
                page.insert_text((x + 6, 196), "1", fontname="dejavu", fontsize=11)
                page.draw_line((x, 200), (x + 24, 200), width=0.6)
                page.insert_text((x, 214), "x+1", fontname="dejavu", fontsize=11)
    doc.save(path)
    doc.close()


def check_look(tmp):
    path = tmp / "looked.pdf"
    looked_pdf(path)
    text = run_extract(path)
    assert "[page 1]\n[look" not in text, text
    assert "[page 2]\n[look: figure]" in text, text
    assert "[page 3]\n[look: maths]" in text, text
    out = tmp / "pages"
    out.mkdir()
    proc = subprocess.run(
        [sys.executable, str(EXTRACT), str(path), "application/pdf", "render", str(out), "2,3,9"],
        capture_output=True,
        text=True,
        check=True,
    )
    assert proc.stdout.split() == [str(out / "2.png"), str(out / "3.png")], proc.stdout
    assert (out / "3.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
    # A stored photo has no extension, and comes back as a JPEG.
    import fitz

    photo = tmp / "photo"
    photo.write_bytes(fitz.Pixmap(fitz.csRGB, 3000, 2000, bytes(3000 * 2000 * 3), False).tobytes("png"))
    proc = subprocess.run(
        [sys.executable, str(EXTRACT), str(photo), "image/png", "render", str(out), "1"],
        capture_output=True,
        text=True,
        check=True,
    )
    assert proc.stdout.split() == [str(out / "1.jpg")], proc.stdout
    assert (out / "1.jpg").read_bytes()[:3] == b"\xff\xd8\xff"


def run_extract(path, media_type="application/pdf", ocr=True):
    proc = subprocess.run(
        [sys.executable, str(EXTRACT), str(path), media_type, *(["ocr"] if ocr else [])],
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

        check_structure(tmp)
        check_look(tmp)
        check_photo(tmp)
    print("extract.py: mixed PDF, OCR accuracy, 40-page textbook, printed page numbers and structure ok")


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
