#!/usr/bin/env python3
"""Prints the text of a PDF, Word, PowerPoint, Excel, OpenDocument or CSV file, for dancho to read.

argv[1] is the file, argv[2] its media type. Text goes to stdout; nothing is
written anywhere else.
"""

import re
import sys

PDF = "application/pdf"
DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
PPTX = "application/vnd.openxmlformats-officedocument.presentationml.presentation"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
CSV = "text/csv"
XLS = "application/vnd.ms-excel"
ODS = "application/vnd.oasis.opendocument.spreadsheet"
OLE = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"
# The server keeps far less than this; a huge sheet only needs to stop early.
MAX_CHARS = 2_000_000


def pdf(path):
    from pypdf import PdfReader

    reader = PdfReader(path)
    pages = []
    for number, page in enumerate(reader.pages, start=1):
        text = (page.extract_text() or "").strip()
        if text:
            pages.append(f"[page {number}]\n{text}")
    return "\n\n".join(pages)


def docx(path):
    from docx import Document

    doc = Document(path)
    lines = []
    for p in doc.paragraphs:
        if not p.text.strip():
            continue
        style = p.style.name if p.style is not None else ""
        if style == "Title":
            lines.append(f"# {p.text}")
        elif style.startswith("Heading "):
            level = style.removeprefix("Heading ")
            lines.append("#" * (int(level) + 1 if level.isdigit() else 2) + f" {p.text}")
        elif style.startswith("List"):
            lines.append(f"- {p.text}")
        else:
            lines.append(p.text)
    for table in doc.tables:
        for row in table.rows:
            lines.append(" | ".join(cell.text.strip() for cell in row.cells))
    return "\n".join(lines)


def pptx(path):
    from pptx import Presentation

    slides = []
    for number, slide in enumerate(Presentation(path).slides, start=1):
        lines = [f"[slide {number}]"]
        for shape in slide.shapes:
            if shape.has_text_frame and shape.text_frame.text.strip():
                lines.append(shape.text_frame.text.strip())
        if slide.has_notes_slide and slide.notes_slide.notes_text_frame.text.strip():
            lines.append("Notes: " + slide.notes_slide.notes_text_frame.text.strip())
        slides.append("\n".join(lines))
    return "\n\n".join(slides)


def cell(value):
    if value is None:
        return ""
    if isinstance(value, float) and value.is_integer():
        return str(int(value))
    if isinstance(value, float):
        # 0.4663677130044843 says no more than 0.466367713004.
        return format(value, ".12g")
    if hasattr(value, "isoformat"):
        text = value.isoformat()
        return text.removesuffix("T00:00:00")
    return str(value).replace("\n", " ").strip()


def grid(rows, numbered=False):
    """Rows numbered and columns lettered as in Excel, so cells can be named.
    `numbered` rows come as (row number, cells), for sheets that skip empty ones."""
    from openpyxl.utils import get_column_letter

    lines, width, size = [], 0, 0
    for number, row in rows if numbered else enumerate(rows, start=1):
        cells = [cell(v) for v in row]
        while cells and not cells[-1]:
            cells.pop()
        if not cells:
            continue
        width = max(width, len(cells))
        line = f"{number} | " + " | ".join(cells)
        lines.append(line)
        size += len(line)
        if size > MAX_CHARS:
            break
    if not lines:
        return ""
    header = "  | " + " | ".join(get_column_letter(i) for i in range(1, width + 1))
    return "\n".join([header, *lines])


def xlsx(path):
    from openpyxl import load_workbook

    # Formulas and the values Excel last computed for them are kept apart.
    values = load_workbook(path, read_only=True, data_only=True)
    formulas = load_workbook(path, read_only=True, data_only=False)
    sheets = []
    for number, (shown, written) in enumerate(zip(values.worksheets, formulas.worksheets), start=1):
        rows = []
        for value_row, formula_row in zip(shown.iter_rows(values_only=True), written.iter_rows(values_only=True)):
            row = []
            for value, formula in zip(value_row, formula_row):
                # Text that merely starts with "=" reads back the same both ways.
                if isinstance(formula, str) and formula.startswith("=") and formula != value:
                    row.append(formula if value is None else f"{cell(value)} [{formula}]")
                else:
                    row.append(value)
            rows.append(row)
        sheets.append(f"[sheet {number}: {shown.title}]\n{grid(rows)}")
    return "\n\n".join(sheets)


def decoded(raw):
    # Excel in Bulgarian saves text in Windows-1251 unless told otherwise.
    for encoding in ("utf-8-sig", "cp1251"):
        try:
            return raw.decode(encoding)
        except UnicodeDecodeError:
            continue
    return raw.decode("utf-8", errors="replace")


def csv_text(path):
    return table_text(decoded(open(path, "rb").read()))


def table_text(text):
    import csv

    try:
        dialect = csv.Sniffer().sniff(text[:8192], delimiters=",;\t")
    except csv.Error:
        dialect = csv.excel
    return grid(csv.reader(text.splitlines(), dialect))


def xls(path):
    """A real .xls, or what banks and accounting programs save under that name:
    an HTML table, Excel 2003 XML or plain text, all of which Excel opens."""
    raw = open(path, "rb").read()
    if raw.startswith(OLE):
        return xls_binary(path)
    text = decoded(raw)
    if "urn:schemas-microsoft-com:office:spreadsheet" in text[:5000]:
        return spreadsheet_xml(text)
    if "<table" in text.lower():
        return html_tables(text)
    return table_text(text)


def xls_binary(path):
    import xlrd

    book = xlrd.open_workbook(path, on_demand=True)
    sheets = []
    for number in range(book.nsheets):
        sheet = book.sheet_by_index(number)
        rows = []
        for r in range(sheet.nrows):
            row = []
            for c in sheet.row(r):
                if c.ctype == xlrd.XL_CELL_DATE:
                    try:
                        row.append(xlrd.xldate_as_datetime(c.value, book.datemode))
                    except (ValueError, OverflowError, xlrd.xldate.XLDateError):
                        row.append(c.value)
                elif c.ctype == xlrd.XL_CELL_BOOLEAN:
                    row.append("TRUE" if c.value else "FALSE")
                elif c.ctype == xlrd.XL_CELL_ERROR:
                    row.append(xlrd.error_text_from_code.get(c.value, "#ERROR"))
                else:
                    row.append(c.value)
            rows.append(row)
        sheets.append(f"[sheet {number + 1}: {sheet.name}]\n{grid(rows)}")
        book.unload_sheet(number)
    return "\n\n".join(sheets)


def spreadsheet_xml(text):
    from xml.etree import ElementTree

    ss = "{urn:schemas-microsoft-com:office:spreadsheet}"
    root = ElementTree.fromstring(text.encode("utf-8"))
    sheets = []
    for number, sheet in enumerate(root.iter(f"{ss}Worksheet"), start=1):

        def rows(sheet=sheet):
            r = 0
            for row in sheet.iter(f"{ss}Row"):
                r = int(row.get(f"{ss}Index", r + 1))
                cells, c = [], 0
                for cell_el in row.iter(f"{ss}Cell"):
                    c = int(cell_el.get(f"{ss}Index", c + 1))
                    cells.extend([""] * (c - 1 - len(cells)))
                    data = cell_el.find(f"{ss}Data")
                    value = "".join(data.itertext()) if data is not None else ""
                    if data is not None and data.get(f"{ss}Type") == "DateTime":
                        value = value.removesuffix(".000").removesuffix("T00:00:00")
                    formula = cell_el.get(f"{ss}Formula")
                    cells.append(f"{value} [{formula}]" if formula else value)
                    c += int(cell_el.get(f"{ss}MergeAcross", 0))
                yield r, cells

        sheets.append(f"[sheet {number}: {sheet.get(f'{ss}Name', number)}]\n{grid(rows(), numbered=True)}")
    return "\n\n".join(sheets)


def html_tables(text):
    from html.parser import HTMLParser

    class Tables(HTMLParser):
        def __init__(self):
            super().__init__()
            self.tables, self.cell, self.span = [], None, 1

        def handle_starttag(self, tag, attrs):
            if tag == "table":
                self.tables.append([])
            elif tag == "tr" and self.tables:
                self.tables[-1].append([])
            elif tag in ("td", "th") and self.tables and self.tables[-1]:
                self.cell = []
                span = dict(attrs).get("colspan") or "1"
                self.span = int(span) if span.isdigit() else 1
            elif tag == "br" and self.cell is not None:
                self.cell.append(" ")

        def handle_endtag(self, tag):
            if tag in ("td", "th") and self.cell is not None:
                self.tables[-1][-1].append(" ".join("".join(self.cell).split()))
                self.tables[-1][-1].extend([""] * (min(self.span, 100) - 1))
                self.cell = None

        def handle_data(self, data):
            if self.cell is not None:
                self.cell.append(data)

    parser = Tables()
    parser.feed(text)
    tables = [t for t in parser.tables if any(any(row) for row in t)]
    return "\n\n".join(f"[table {n}]\n{grid(t)}" for n, t in enumerate(tables, start=1))


TABLE = "{urn:oasis:names:tc:opendocument:xmlns:table:1.0}"
OFFICE = "{urn:oasis:names:tc:opendocument:xmlns:office:1.0}"
TEXT = "{urn:oasis:names:tc:opendocument:xmlns:text:1.0}"
# Repeats past the last cell fill a sheet out to its edge; only what is used is kept.
MAX_REPEAT = 16384
MAX_ODS_XML = 200_000_000


def ods(path):
    import zipfile
    from xml.etree import ElementTree

    with zipfile.ZipFile(path) as z:
        # A few megabytes can unpack to gigabytes.
        if z.getinfo("content.xml").file_size > MAX_ODS_XML:
            sys.exit("the spreadsheet is too large to read")
        root = ElementTree.fromstring(z.read("content.xml"))
    sheets = []
    for number, table in enumerate(root.iter(f"{TABLE}table"), start=1):

        def rows(table=table):
            r = 0
            for row in table.iter(f"{TABLE}table-row"):
                repeat = int(row.get(f"{TABLE}number-rows-repeated", 1))
                cells = ods_cells(row)
                if cells:
                    for i in range(min(repeat, MAX_REPEAT)):
                        yield r + i + 1, cells
                r += repeat

        sheets.append(f"[sheet {number}: {table.get(f'{TABLE}name', number)}]\n{grid(rows(), numbered=True)}")
    return "\n\n".join(sheets)


def ods_cells(row):
    cells, empty = [], 0
    for c in row:
        if c.tag not in (f"{TABLE}table-cell", f"{TABLE}covered-table-cell"):
            continue
        repeat = int(c.get(f"{TABLE}number-columns-repeated", 1))
        value = ods_value(c)
        if value == "":
            empty += repeat
            continue
        cells.extend([""] * empty)
        empty = 0
        cells.extend([value] * min(repeat, MAX_REPEAT))
    return cells


def ods_value(c):
    kind = c.get(f"{OFFICE}value-type")
    shown = "\n".join("".join(p.itertext()) for p in c.findall(f"{TEXT}p"))
    if kind in ("float", "percentage", "currency"):
        value = cell(float(c.get(f"{OFFICE}value", "nan")))
    elif kind == "date":
        value = c.get(f"{OFFICE}date-value", shown).removesuffix("T00:00:00")
    elif kind == "boolean":
        value = c.get(f"{OFFICE}boolean-value", "").upper()
    else:
        value = shown
    formula = c.get(f"{TABLE}formula")
    if formula:
        formula = excel_formula(formula)
        return f"{value} [{formula}]" if value else formula
    return value


def excel_formula(formula):
    """OpenDocument's `of:=SUM([.B2:.B4])` as Excel writes it, `=SUM(B2:B4)`."""

    def ref(match):
        parts = []
        for part in match.group(1).split(":"):
            sheet, _, at = part.rpartition(".")
            sheet = sheet.lstrip("$").strip("'")
            parts.append(f"{sheet}!{at}" if sheet else at)
        return ":".join(parts)

    formula = re.sub(r"^[a-z]+:(?==)", "", formula)
    return re.sub(r"\[([^\]]+)\]", ref, formula).replace(";", ",")


# A page with fewer letters than this is treated as a scan (or a heading plus a
# picture) and OCR is tried. Clean printed text is well above it.
SHORT_LETTERS = 30
MAX_PAGES = 5000
OCR_TIMEOUT = 90
# Icons and bullets are smaller than a photographed page or a slide screenshot.
MIN_IMAGE_BYTES = 12_000


def letter_count(text):
    return sum(ch.isalpha() for ch in text or "")


def needs_ocr(text):
    return letter_count(text) < SHORT_LETTERS


def classify_text(text, ocr_text):
    """What to keep from a text layer and an OCR reading of the same page.

    A real heading shorter than the threshold is kept. OCR replaces the page
    only when it actually found words. Otherwise the page is empty.
    """
    text = (text or "").strip()
    ocr_text = (ocr_text or "").strip()
    if not needs_ocr(text):
        return text, False, False
    if letter_count(ocr_text) >= 10:
        return ocr_text, True, False
    if letter_count(text) >= 1:
        return text, False, False
    return "", False, True


def unit_text(kind, number, body, *, ocr, empty):
    if empty or not (body or "").strip():
        return f"[{kind} {number}: no text]"
    tag = ": ocr" if ocr else ""
    return f"[{kind} {number}{tag}]\n{body.strip()}"


def emit(event):
    import json

    print(json.dumps(event, ensure_ascii=False), flush=True)


def tesseract_ready():
    import shutil

    return shutil.which("tesseract") is not None


def fitz_ready():
    try:
        import fitz  # noqa: F401
    except ImportError:
        return False
    return True


def tesseract_ocr(data):
    """Reads an image with Tesseract, Bulgarian and English together.

    An empty string means the tool is missing, the page timed out, or nothing
    was recognised. The caller decides whether that is a missing tool.
    """
    import shutil
    import subprocess

    if not data or not shutil.which("tesseract"):
        return ""
    for lang in ("bul+eng", "eng"):
        try:
            proc = subprocess.run(
                ["tesseract", "stdin", "stdout", "-l", lang, "--psm", "6"],
                input=data,
                capture_output=True,
                timeout=OCR_TIMEOUT,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            return ""
        if proc.returncode == 0:
            return proc.stdout.decode("utf-8", "replace").strip()
    return ""


def render_pdf_page(doc, index):
    import fitz

    page = doc[index]
    if page.rect.width <= 0 or page.rect.height <= 0:
        return None
    scale = 200 / 72
    pixels = page.rect.width * scale * page.rect.height * scale
    if pixels > 8_000_000:
        scale = (8_000_000 / (page.rect.width * page.rect.height)) ** 0.5
    pix = page.get_pixmap(matrix=fitz.Matrix(scale, scale), alpha=False)
    return pix.tobytes("png")


def stream_pdf(path, render=None, ocr=None, ocr_ready=None):
    """One event per page, including pages with no text layer.

    `render(index) -> png bytes` and `ocr(png) -> text` stand in for PyMuPDF
    and Tesseract in tests. Without them, a machine that has both is used,
    and one that does not says so in `ocr_available` rather than dropping pages.
    """
    from pypdf import PdfReader

    reader = PdfReader(path)
    total = len(reader.pages)
    if total > MAX_PAGES:
        sys.exit(f"the file has {total} pages; at most {MAX_PAGES} can be read")
    if ocr_ready is None:
        ocr_ready = tesseract_ready() and fitz_ready()
    doc = None
    if ocr_ready and render is None:
        import fitz

        doc = fitz.open(path)
    recognise = ocr or tesseract_ocr
    emit({"event": "start", "pages": total, "slides": 0})
    empty = ocr_n = 0
    available = True
    try:
        for number, page in enumerate(reader.pages, start=1):
            raw = (page.extract_text() or "").strip()
            image_text = ""
            if needs_ocr(raw):
                image = None
                if render is not None:
                    image = render(number - 1)
                elif doc is not None:
                    image = render_pdf_page(doc, number - 1)
                if image is None:
                    available = False
                else:
                    image_text = recognise(image) or ""
            body, used, is_empty = classify_text(raw, image_text)
            if is_empty:
                empty += 1
            if used:
                ocr_n += 1
            emit(
                {
                    "event": "unit",
                    "kind": "page",
                    "n": number,
                    "text": unit_text("page", number, body, ocr=used, empty=is_empty),
                    "ocr": used,
                    "empty": is_empty,
                }
            )
    finally:
        if doc is not None:
            doc.close()
    emit(
        {
            "event": "done",
            "pages": total,
            "empty_pages": empty,
            "ocr_pages": ocr_n,
            "tables": 0,
            "slides": 0,
            "ocr_available": available,
        }
    )


def stream_pptx(path):
    from pptx import Presentation
    from pptx.enum.shapes import MSO_SHAPE_TYPE

    slides = list(Presentation(path).slides)
    ready = tesseract_ready()
    emit({"event": "start", "pages": len(slides), "slides": len(slides)})
    empty = ocr_n = tables = 0
    available = True
    for number, slide in enumerate(slides, start=1):
        lines = []
        pictures = []
        for shape in slide.shapes:
            if getattr(shape, "has_table", False):
                tables += 1
                for row in shape.table.rows:
                    lines.append(" | ".join(cell.text.strip() for cell in row.cells))
                continue
            if getattr(shape, "has_text_frame", False) and shape.text_frame.text.strip():
                lines.append(shape.text_frame.text.strip())
            try:
                picture = shape.shape_type == MSO_SHAPE_TYPE.PICTURE
            except (AttributeError, ValueError):
                picture = False
            if not picture:
                continue
            try:
                blob = shape.image.blob
            except (AttributeError, ValueError, OSError):
                blob = b""
            if len(blob) < MIN_IMAGE_BYTES:
                continue
            if not ready:
                available = False
                continue
            got = tesseract_ocr(blob)
            if letter_count(got) >= 10:
                pictures.append(got)
        if slide.has_notes_slide and slide.notes_slide.notes_text_frame.text.strip():
            lines.append("Notes: " + slide.notes_slide.notes_text_frame.text.strip())
        body = "\n".join(lines + pictures).strip()
        used = bool(pictures)
        is_empty = not body
        if is_empty:
            empty += 1
        if used:
            ocr_n += 1
        emit(
            {
                "event": "unit",
                "kind": "slide",
                "n": number,
                "text": unit_text("slide", number, body, ocr=used, empty=is_empty),
                "ocr": used,
                "empty": is_empty,
            }
        )
    emit(
        {
            "event": "done",
            "pages": len(slides),
            "empty_pages": empty,
            "ocr_pages": ocr_n,
            "tables": tables,
            "slides": len(slides),
            "ocr_available": available,
        }
    )


def stream_docx(path):
    from docx import Document

    doc = Document(path)
    body = docx(path)
    ready = tesseract_ready()
    images = []
    available = True
    for rel in doc.part.rels.values():
        if "image" not in rel.reltype:
            continue
        try:
            blob = rel.target_part.blob
        except (AttributeError, ValueError, OSError):
            continue
        if len(blob) < MIN_IMAGE_BYTES:
            continue
        if not ready:
            available = False
            continue
        got = tesseract_ocr(blob)
        if letter_count(got) >= 10:
            images.append(got)
    emit({"event": "start", "pages": None, "slides": 0})
    parts = [body] if body.strip() else []
    for number, text in enumerate(images, start=1):
        parts.append(unit_text("image", number, text, ocr=True, empty=False))
    whole = "\n\n".join(parts)
    emit(
        {
            "event": "unit",
            "kind": "document",
            "n": 1,
            "text": whole,
            "ocr": bool(images),
            "empty": not whole.strip(),
        }
    )
    emit(
        {
            "event": "done",
            "pages": 0,
            "empty_pages": 0 if whole.strip() else 1,
            "ocr_pages": len(images),
            "tables": len(doc.tables),
            "slides": 0,
            "ocr_available": available,
        }
    )


def stream_text(text, slides=0, tables=0):
    """A spreadsheet or other file the existing reader already returns whole."""
    emit({"event": "start", "pages": None, "slides": slides})
    emit(
        {
            "event": "unit",
            "kind": "document",
            "n": 1,
            "text": text,
            "ocr": False,
            "empty": not text.strip(),
        }
    )
    emit(
        {
            "event": "done",
            "pages": 0,
            "empty_pages": 0 if text.strip() else 1,
            "ocr_pages": 0,
            "tables": tables,
            "slides": slides,
            "ocr_available": True,
        }
    )


def main():
    stream = "--stream" in sys.argv[1:]
    args = [arg for arg in sys.argv[1:] if arg != "--stream"]
    path, media_type = args[0], args[1]
    if stream:
        if media_type == PDF:
            stream_pdf(path)
        elif media_type == DOCX:
            stream_docx(path)
        elif media_type == PPTX:
            stream_pptx(path)
        elif media_type == XLSX:
            stream_text(xlsx(path))
        elif media_type == CSV:
            stream_text(csv_text(path))
        elif media_type == XLS:
            stream_text(xls(path))
        elif media_type == ODS:
            stream_text(ods(path))
        else:
            sys.exit(f"cannot read {media_type}")
        return
    if media_type == PDF:
        text = pdf(path)
    elif media_type == DOCX:
        text = docx(path)
    elif media_type == PPTX:
        text = pptx(path)
    elif media_type == XLSX:
        text = xlsx(path)
    elif media_type == CSV:
        text = csv_text(path)
    elif media_type == XLS:
        text = xls(path)
    elif media_type == ODS:
        text = ods(path)
    else:
        sys.exit(f"cannot read {media_type}")
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
