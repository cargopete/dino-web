#!/usr/bin/env python3
"""Prints the text of a PDF, Word, PowerPoint, Excel or CSV file, for dancho to read.

argv[1] is the file, argv[2] its media type. Text goes to stdout; nothing is
written anywhere else.
"""

import sys

PDF = "application/pdf"
DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
PPTX = "application/vnd.openxmlformats-officedocument.presentationml.presentation"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
CSV = "text/csv"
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
    if hasattr(value, "isoformat"):
        text = value.isoformat()
        return text.removesuffix("T00:00:00")
    return str(value).replace("\n", " ").strip()


def grid(rows):
    """Rows numbered and columns lettered as in Excel, so cells can be named."""
    from openpyxl.utils import get_column_letter

    lines, width, size = [], 0, 0
    for number, row in enumerate(rows, start=1):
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


def csv_text(path):
    import csv

    raw = open(path, "rb").read()
    # Excel in Bulgarian saves CSV in Windows-1251 unless told otherwise.
    for encoding in ("utf-8-sig", "cp1251"):
        try:
            text = raw.decode(encoding)
            break
        except UnicodeDecodeError:
            continue
    else:
        text = raw.decode("utf-8", errors="replace")
    try:
        dialect = csv.Sniffer().sniff(text[:8192], delimiters=",;\t")
    except csv.Error:
        dialect = csv.excel
    return grid(csv.reader(text.splitlines(), dialect))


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
    else:
        sys.exit(f"cannot read {media_type}")
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
