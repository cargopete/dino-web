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


def main():
    path, media_type = sys.argv[1], sys.argv[2]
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
