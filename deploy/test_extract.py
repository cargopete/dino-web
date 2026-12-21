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
        if number == 5:
            # A subsection the bookmarks leave out, set larger than the body.
            page.insert_text((72, 80), "Returning the Deposit", fontname="dejavu", fontsize=16)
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
    doc.sections[0].header.paragraphs[0].text = "Lease No. 7"
    doc.sections[0].footer.paragraphs[0].text = "Confidential"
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


ODF_MANIFEST = """<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"/>"""
ODF_NS = (
    'xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
    'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
    'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
    'xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" '
    'xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"'
)


def odf(path, mimetype, body):
    import zipfile

    with zipfile.ZipFile(path, "w") as z:
        z.writestr(zipfile.ZipInfo("mimetype"), mimetype)
        z.writestr("META-INF/manifest.xml", ODF_MANIFEST)
        z.writestr("content.xml", f'<?xml version="1.0" encoding="UTF-8"?><office:document-content {ODF_NS}><office:body>{body}</office:body></office:document-content>')


def check_formats(tmp):
    """Plain text, Markdown, HTML, EPUB, ODT, ODP and RTF, each read as text."""
    import zipfile

    (tmp / "notes.txt").write_bytes("Бележки: наемът е 500 лв.".encode("cp1251"))
    assert run_extract(tmp / "notes.txt", "text/plain", ocr=False) == "Бележки: наемът е 500 лв."

    (tmp / "notes.md").write_text("# Наем\n\n- 500 лв.\n", encoding="utf-8")
    assert run_extract(tmp / "notes.md", "text/markdown", ocr=False).startswith("# Наем\n")

    page = (
        "<html><head><title>x</title><style>p{}</style></head><body><nav>Menu</nav>"
        "<h1>Lease</h1><p>The rent is <b>500</b> leva.</p><script>alert(1)</script>"
        "<ul><li>Deposit</li></ul><table><tr><th>Month</th><th>Rent</th></tr>"
        "<tr><td>May</td><td>500</td></tr></table><img alt='A floor plan'></body></html>"
    )
    (tmp / "page.html").write_text(page, encoding="utf-8")
    text = run_extract(tmp / "page.html", "text/html", ocr=False)
    assert text.splitlines()[:3] == ["# Lease", "The rent is 500 leva.", "- Deposit"], text
    assert "| Month | Rent |\n|---|---|\n| May | 500 |" in text, text
    assert "[image: A floor plan]" in text, text
    assert "Menu" not in text and "alert" not in text and "p{}" not in text, text

    with zipfile.ZipFile(tmp / "book.epub", "w") as z:
        z.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip")
        z.writestr("META-INF/container.xml", '<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>')
        z.writestr("OEBPS/content.opf", '<package xmlns="http://www.idpf.org/2007/opf"><manifest><item id="a" href="one.xhtml"/><item id="b" href="text/two.xhtml"/></manifest><spine><itemref idref="b"/><itemref idref="a"/></spine></package>')
        z.writestr("OEBPS/one.xhtml", "<html><body><h1>Second</h1><p>Later text.</p></body></html>")
        z.writestr("OEBPS/text/two.xhtml", "<html><body><h1>First</h1><p>Глава първа.</p></body></html>")
    text = run_extract(tmp / "book.epub", "application/epub+zip", ocr=False)
    assert text == "[chapter 1]\n# First\nГлава първа.\n\n[chapter 2]\n# Second\nLater text.", text

    odf(tmp / "lease.odt", "application/vnd.oasis.opendocument.text",
        '<office:text><text:h text:outline-level="1">Наем</text:h><text:p>Цена:<text:s text:c="2"/>500 лв.</text:p>'
        '<table:table><table:table-row><table:table-cell><text:p>Month</text:p></table:table-cell>'
        '<table:table-cell><text:p>Rent</text:p></table:table-cell></table:table-row></table:table>'
        '<text:list><text:list-item><text:p>Deposit</text:p></text:list-item></text:list></office:text>')
    text = run_extract(tmp / "lease.odt", "application/vnd.oasis.opendocument.text", ocr=False)
    assert text == "# Наем\nЦена: 500 лв.\n| Month | Rent |\n|---|---|\n- Deposit", text

    odf(tmp / "deck.odp", "application/vnd.oasis.opendocument.presentation",
        '<office:presentation><draw:page><draw:frame presentation:class="title"><draw:text-box><text:p>Rent</text:p>'
        '</draw:text-box></draw:frame><draw:frame><draw:text-box><text:p>500 leva</text:p></draw:text-box></draw:frame>'
        '</draw:page><draw:page><draw:frame><draw:text-box><text:p>Second slide</text:p></draw:text-box></draw:frame>'
        '</draw:page></office:presentation>')
    text = run_extract(tmp / "deck.odp", "application/vnd.oasis.opendocument.presentation", ocr=False)
    assert text == "[slide 1]\n## Rent\n500 leva\n\n[slide 2]\nSecond slide", text
    text = run_extract(tmp / "deck.odp", "application/vnd.oasis.opendocument.presentation")
    assert text.startswith("[file pages=2]\n[slide 1]\n## Rent"), text

    rtf = (
        r"{\rtf1\ansi\ansicpg1251\deff0{\fonttbl{\f0 Arial;}}{\*\generator Word;}"
        r"\f0 \'cd\'e0\'e5\'ec: 500 \'eb\'e2.\par {\b Deposit}\tab 1000\u8364?\par}"
    )
    (tmp / "lease.rtf").write_text(rtf, encoding="ascii")
    text = run_extract(tmp / "lease.rtf", "application/rtf", ocr=False)
    assert text == "Наем: 500 лв.\nDeposit 1000€", repr(text)


def check_structure(tmp):
    pdf_path, docx_path, pptx_path = tmp / "structured.pdf", tmp / "structured.docx", tmp / "structured.pptx"
    structured_pdf(pdf_path)
    structured_docx(docx_path)
    structured_pptx(pptx_path)

    text = run_extract(pdf_path)
    assert "# Chapter 1 Rent" in text, text
    assert "## 1.2 Deposits" in text, text
    assert "### Returning the Deposit" in text, text
    assert text.count("Chapter 1 Rent") == 1, text
    assert "• Rent" not in text, "the running footer was kept"
    assert "[figure] Figure 1.1 Monthly rent" in text, text
    assert "|Month|Rent|\n|---|---|\n|May|500|" in text, text
    assert len(re.findall(r"\bMonth\b", text)) == 1, text

    text = run_extract(docx_path, DOCX, ocr=False)
    lines = text.splitlines()
    table = next(i for i, line in enumerate(lines) if "Month" in line)
    assert lines.index("## Deposit") > table > lines.index("## Lease"), text
    assert lines[table] == "| Month | Rent |", text
    assert lines[0] == "Header: Lease No. 7" and lines[-1] == "Footer: Confidential", text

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
    # Whether a page is also OCR'd depends on tesseract, not on what is marked.
    assert not re.search(r"\[page 1[^\]]*\]\n\[look", text), text
    assert re.search(r"\[page 2[^\]]*\]\n\[look: figure\]\n", text), text
    assert re.search(r"\[page 3[^\]]*\]\n\[look: maths\]\n", text), text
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


def check_docx_pictures(tmp):
    """A Word file's pictures are marked where they stand and drawn by number;
    an icon is not, and a picture used twice is marked once."""
    import fitz
    from docx import Document
    from docx.shared import Cm

    chart, photo, icon = tmp / "chart.png", tmp / "photo.jpg", tmp / "icon.png"
    fitz.Pixmap(fitz.csRGB, 400, 300, bytes(400 * 300 * 3), False).save(chart)
    photo.write_bytes(fitz.Pixmap(fitz.csRGB, 3000, 2000, bytes(3000 * 2000 * 3), False).tobytes("jpg"))
    fitz.Pixmap(fitz.csRGB, 16, 16, bytes(16 * 16 * 3), False).save(icon)
    doc = Document()
    doc.add_paragraph("Rent by month, as charted below.")
    doc.add_picture(str(icon), width=Cm(0.5))
    doc.add_picture(str(chart), width=Cm(10))
    doc.add_paragraph("The same chart again.")
    doc.add_picture(str(chart), width=Cm(10))
    table = doc.add_table(rows=1, cols=1)
    table.cell(0, 0).paragraphs[0].add_run().add_picture(str(photo), width=Cm(6))
    path = tmp / "pictures.docx"
    doc.save(path)

    lines = run_extract(path, DOCX).splitlines()
    assert [line for line in lines if line.startswith("[picture")] == ["[picture 1]", "[picture 2]"], lines
    assert lines.index("[picture 1]") > lines.index("Rent by month, as charted below."), lines
    assert "[picture" not in run_extract(path, DOCX, ocr=False)

    out = tmp / "pictures"
    out.mkdir()
    proc = subprocess.run(
        [sys.executable, str(EXTRACT), str(path), DOCX, "render", str(out), "1,2,3"],
        capture_output=True,
        text=True,
        check=True,
    )
    assert proc.stdout.split() == [str(out / "1.png"), str(out / "2.jpg")], proc.stdout
    assert (out / "1.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
    drawn = fitz.Pixmap(str(out / "2.jpg"))
    assert max(drawn.width, drawn.height) == 1568, (drawn.width, drawn.height)


def check_legacy(tmp):
    """Word 97 and PowerPoint 97 files, made from the structured ones by LibreOffice."""
    import shutil

    soffice = shutil.which("soffice") or shutil.which("libreoffice")
    if not soffice:
        print("skipped .doc and .ppt: LibreOffice is not installed")
        return
    for modern, old in (("structured.docx", "doc"), ("structured.pptx", "ppt")):
        subprocess.run(
            [soffice, f"-env:UserInstallation=file://{tmp}/profile", "--headless",
             "--convert-to", old, "--outdir", str(tmp / "legacy"), str(tmp / modern)],
            capture_output=True, check=True, timeout=120,
        )
    text = run_extract(tmp / "legacy" / "structured.doc", "application/msword", ocr=False)
    assert "## Lease" in text and "| Month | Rent |" in text, text
    text = run_extract(tmp / "legacy" / "structured.ppt", "application/vnd.ms-powerpoint")
    assert text.startswith("[file pages=") and "Rent in 2027" in text, text


def check_bare_names(tmp):
    """Uploads are stored under an id with no extension, so every reader must cope."""
    import shutil
    from openpyxl import Workbook

    book = Workbook()
    book.active.title = "OVN_DRN_OA_HH"
    book.active.append(["Месец", "Депозити"])
    book.active.append(["2025-12", 1234.5])
    other = book.create_sheet("TIME_OA_HH")
    other.append(["Общо", 10])
    other.append(["Удвоено", "=B1*2"])
    book.save(tmp / "bnb.xlsx")
    kinds = {
        "bnb.xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "structured.pdf": "application/pdf",
        "structured.docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "structured.pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    }
    for name, media_type in kinds.items():
        bare = tmp / ("bare-" + name.replace(".", "-"))
        shutil.copy(tmp / name, bare)
        want = run_extract(tmp / name, media_type, ocr=False)
        assert want.strip(), name
        assert run_extract(bare, media_type, ocr=False) == want, name
    text = run_extract(tmp / "bnb.xlsx", kinds["bnb.xlsx"], ocr=False)
    assert "[sheet 1: OVN_DRN_OA_HH]" in text and "[sheet 2: TIME_OA_HH]" in text, text
    assert "1234.5" in text and "=B1*2" in text, text


def check_mislabelled_spreadsheets(tmp):
    """A file named .xlsx that is an HTML table, Excel XML or an .xlsx sent as .xls
    is read by what it holds (#491)."""
    from openpyxl import Workbook

    xlsx_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    xls_type = "application/vnd.ms-excel"
    (tmp / "html.xlsx").write_text("<html><table><tr><td>Месец</td><td>Сума</td></tr><tr><td>2025-12</td><td>1234.5</td></tr></table></html>", encoding="cp1251")
    text = run_extract(tmp / "html.xlsx", xlsx_type, ocr=False)
    assert "1 | Месец | Сума" in text and "2 | 2025-12 | 1234.5" in text, text
    (tmp / "plain.xlsx").write_text("Месец;Сума\n2025-12;1234.5\n", encoding="cp1251")
    text = run_extract(tmp / "plain.xlsx", xlsx_type, ocr=False)
    assert "2 | 2025-12 | 1234.5" in text, text
    book = Workbook()
    book.active.append(["Месец", "Сума"])
    book.save(tmp / "real.xls")
    text = run_extract(tmp / "real.xls", xls_type, ocr=False)
    assert "1 | Месец | Сума" in text, text


def check_bnb_spreadsheet_shapes(tmp):
    """Excel 2003 XML declared as windows-1251, and an .xlsx whose styles openpyxl
    rejects, are read instead of failing or turning into mojibake (#491)."""
    import zipfile

    from openpyxl import Workbook

    xlsx_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    xml = (
        '<?xml version="1.0" encoding="windows-1251"?>\n'
        '<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" '
        'xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet"><Worksheet ss:Name="Курсове"><Table>'
        '<Row><Cell><Data ss:Type="String">Валута</Data></Cell><Cell><Data ss:Type="String">Курс</Data></Cell></Row>'
        '<Row><Cell><Data ss:Type="String">USD</Data></Cell><Cell><Data ss:Type="Number">1.7</Data></Cell></Row>'
        "</Table></Worksheet></Workbook>"
    )
    (tmp / "rates.xlsx").write_bytes(xml.encode("cp1251"))
    text = run_extract(tmp / "rates.xlsx", xlsx_type, ocr=False)
    assert "Курсове" in text and "1 | Валута | Курс" in text and "2 | USD | 1.7" in text, text

    book = Workbook()
    book.active.append(["Валута", "Курс"])
    book.active.append(["USD", 1.7])
    book.save(tmp / "good.xlsx")
    with zipfile.ZipFile(tmp / "good.xlsx") as src, zipfile.ZipFile(tmp / "strict.xlsx", "w") as out:
        for name in src.namelist():
            data = src.read(name)
            if name == "xl/styles.xml":
                data = (
                    b'<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                    b'<cellXfs count="1"><xf numFmtId="x" fontId="9"/></cellXfs></styleSheet>'
                )
            out.writestr(name, data)
    text = run_extract(tmp / "strict.xlsx", xlsx_type, ocr=False)
    assert "Валута | Курс" in text and "USD | 1.7" in text, text


def check_empty_columns(tmp):
    """A column empty all the way down is left out, and the letters still name the rest."""
    from openpyxl import Workbook

    book = Workbook()
    book.active["A1"] = "Година"
    book.active["CZ1"] = "Общо"
    book.active["A2"] = 2025
    book.active["CZ2"] = 42
    book.save(tmp / "sparse.xlsx")
    text = run_extract(tmp / "sparse.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", ocr=False)
    assert text == "[sheet 1: Sheet]\n  | A | CZ\n1 | Година | Общо\n2 | 2025 | 42", text


def check_docx_maths(tmp):
    """Equations come back as LaTeX where they stand. The fixture is our own
    Word export of invented formulas (web/scripts/maths-fixture.mjs)."""
    from docx import Document
    from docx.opc.constants import RELATIONSHIP_TYPE
    from docx.opc.packuri import PackURI
    from docx.opc.part import Part
    from docx.oxml import parse_xml

    docx_type = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    lines = run_extract(ROOT / "fixtures" / "maths.docx", docx_type, ocr=False).splitlines()
    for line in (
        r"$$x=\frac{-b\pm \sqrt{b^{2}-4ac}}{2a}$$",
        r"$$\sum_{k=1}^{n}k^{2}=\frac{n(n+1)(2n+1)}{6}$$",
        r"Inline, the radius $r_{max}=\sqrt[3]{\frac{3V}{4\pi}}$ stands between words, and $\sin\theta \le 1$.",
        r"$$\int_{0}^{1}t^{2}\,dt=\lim_{h\to 0}\prod_{i=1}^{m}a_{i}^{(h)}$$",
        r"$$(\begin{matrix} p & q \\ r & s \end{matrix})(\genfrac{}{}{0pt}{}{n}{2})\hat{y}+\vec{v}+\overline{AB}+\underbrace{u+w}_{two}\in \mathbb{R}$$",
        r"| Distance | $d=\mid x_{2}-x_{1}\mid$ |",
        r"| Mean | $\bar{z}=\frac{1}{N}\sum_{j}z_{j}$ |",
    ):
        assert line in lines, f"missing {line}\nin {lines}"

    # What Word writes and our export does not, and an element with no rule.
    def m(body):
        ns = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"'
        return parse_xml(f"<w:p {ns}>{body}</w:p>")[0]

    def r(t):
        return f"<m:r><m:t>{t}</m:t></m:r>"

    def e(t, name="e"):
        return f"<m:{name}>{r(t)}</m:{name}>"

    cases = {
        r"$\sum_{i}^{n} a$": f'<m:oMath><m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr>{e("i", "sub")}{e("n", "sup")}{e("a")}</m:nary></m:oMath>',
        r"$\left[ x\vert y \right]$": f'<m:oMath><m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr>{e("x")}{e("y")}</m:d></m:oMath>',
        r"$\cos{z}$": f'<m:oMath><m:func><m:fName><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>cos</m:t></m:r></m:fName>{e("z")}</m:func></m:oMath>',
        r"$\begin{aligned} a&=1 \\ b&=2 \end{aligned}$": f'<m:oMath><m:eqArr>{e("a&amp;=1")}{e("b&amp;=2")}</m:eqArr></m:oMath>',
        "$kept$": f"<m:oMath><m:somethingNew>{e('kept')}</m:somethingNew></m:oMath>",
        "$new$": f'<w:ins w:id="1" w:author="a"><m:oMath>{r("new")}</m:oMath></w:ins>',
    }
    doc = Document()
    for xml in cases.values():
        doc.add_paragraph("before ")._p.append(m(xml))
    doc.add_paragraph("struck ")._p.append(m(f'<w:del w:id="2" w:author="a"><m:oMath>{r("old")}</m:oMath></w:del>'))
    doc.element.body.insert(0, m(f"<m:oMathPara><m:oMath>{r('alone')}</m:oMath></m:oMathPara>"))
    doc.sections[0].header.paragraphs[0]._p.append(m(f"<m:oMath>{r('top')}</m:oMath>"))
    note = (
        '<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
        'xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">'
        f'<w:footnote w:id="1"><w:p><m:oMath>{r("foot")}</m:oMath></w:p></w:footnote></w:footnotes>'
    )
    part = Part(PackURI("/word/footnotes.xml"), "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml", note.encode(), doc.part.package)
    doc.part.relate_to(part, RELATIONSHIP_TYPE.FOOTNOTES)
    path = tmp / "word-maths.docx"
    doc.save(path)
    lines = run_extract(path, docx_type, ocr=False).splitlines()
    want = ["Header: $top$", "$$alone$$", *(f"before {case}" for case in cases), "struck", "Footnotes:", "[^1] $foot$"]
    assert lines == want, f"got {lines}\nwant {want}"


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
        # The server takes the vision marks off, as here.
        if current is not None and not line.startswith("[look: "):
            found[current].append(line)
    return {key: "\n".join(body).strip() for key, body in found.items()}


def check():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        check_docx_maths(tmp)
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
        check_bare_names(tmp)
        check_mislabelled_spreadsheets(tmp)
        check_bnb_spreadsheet_shapes(tmp)
        check_empty_columns(tmp)
        check_look(tmp)
        check_docx_pictures(tmp)
        check_legacy(tmp)
        check_formats(tmp)
        check_photo(tmp)
    print("extract.py: mixed PDF, OCR accuracy, 40-page textbook, printed page numbers, structure and Word equations ok")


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
