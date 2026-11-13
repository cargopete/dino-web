#!/usr/bin/env python3
"""Builds a .docx, .pptx or .xlsx from the outline dancho writes.

Reads one JSON object on stdin, writes the file to the path in argv[1]. The
outline is checked here as well as in the server, because it came from a model.
"""

import json
import re
import sys

FONT = "Arial"  # Cyrillic in every Office install.
INK = (0x1A, 0x19, 0x17)
RUST = (0xB0, 0x5F, 0x3A)
MUTED = (0x6E, 0x6A, 0x61)
INLINE = re.compile(r"(\*\*[^*]+\*\*|\*[^*]+\*)")


def runs(text):
    """Splits **bold** and *italic* out of a line, as (text, bold, italic)."""
    for part in INLINE.split(text):
        if not part:
            continue
        if part.startswith("**") and part.endswith("**"):
            yield part[2:-2], True, False
        elif part.startswith("*") and part.endswith("*") and len(part) > 2:
            yield part[1:-1], False, True
        else:
            yield part, False, False


def docx(spec, out):
    from docx import Document
    from docx.shared import Pt, RGBColor, Mm

    # With a base, the blocks go after what that document already holds, and its styles stand.
    doc = Document(spec["base"]) if spec.get("base") else Document()
    for name in ("Normal", "Title", "Heading 1", "Heading 2", "Heading 3", "List Bullet", "List Number"):
        style = doc.styles[name]
        style.font.name = FONT
        style.element.rPr.rFonts.set(
            "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}eastAsia", FONT
        )
    doc.styles["Normal"].font.size = Pt(11)
    for name in ("Title", "Heading 1", "Heading 2", "Heading 3"):
        doc.styles[name].font.color.rgb = RGBColor(*INK)

    def paragraph(text, style=None):
        p = doc.add_paragraph(style=style)
        for chunk, bold, italic in runs(str(text)):
            run = p.add_run(chunk)
            run.bold, run.italic = bold, italic
        return p

    if spec.get("title") and not spec.get("base"):
        doc.add_heading(spec["title"], level=0)
    for block in spec.get("blocks", []):
        kind = block.get("type")
        if kind == "heading":
            doc.add_heading(str(block.get("text", "")), level=max(1, min(3, int(block.get("level", 1)))))
        elif kind == "paragraph":
            paragraph(block.get("text", ""))
        elif kind in ("bullets", "numbered"):
            style = "List Bullet" if kind == "bullets" else "List Number"
            for item in block.get("items", []):
                paragraph(item, style)
        elif kind == "table":
            rows = [[str(c) for c in row] for row in block.get("rows", []) if isinstance(row, list)]
            if not rows:
                continue
            width = max(len(r) for r in rows)
            table = doc.add_table(rows=len(rows), cols=width)
            table.style = "Table Grid"
            for i, row in enumerate(rows):
                for j in range(width):
                    cell = table.cell(i, j)
                    cell.text = ""
                    p = cell.paragraphs[0]
                    for chunk, bold, italic in runs(row[j] if j < len(row) else ""):
                        run = p.add_run(chunk)
                        run.bold = bold or (i == 0 and block.get("header", True))
                        run.italic = italic
            doc.add_paragraph()
        elif kind == "image" and block.get("path"):
            doc.add_picture(block["path"], width=Mm(150))
            if block.get("caption"):
                cap = paragraph(block["caption"])
                cap.runs[0].font.color.rgb = RGBColor(*MUTED) if cap.runs else None
    doc.save(out)


def pptx(spec, out):
    from pptx import Presentation
    from pptx.dml.color import RGBColor
    from pptx.util import Emu, Inches, Pt

    deck = Presentation()
    deck.slide_width, deck.slide_height = Inches(13.333), Inches(7.5)
    W, H = deck.slide_width, deck.slide_height
    blank = deck.slide_layouts[6]

    def text(slide, left, top, width, height, lines, size, color=INK, bold=False):
        box = slide.shapes.add_textbox(left, top, width, height)
        frame = box.text_frame
        frame.word_wrap = True
        for i, line in enumerate(lines):
            p = frame.paragraphs[0] if i == 0 else frame.add_paragraph()
            for chunk, b, it in runs(str(line)):
                run = p.add_run()
                run.text = chunk
                run.font.name, run.font.size = FONT, Pt(size)
                run.font.bold, run.font.italic = bold or b, it
                run.font.color.rgb = RGBColor(*color)
        return frame

    def accent(slide, top):
        bar = slide.shapes.add_shape(1, Inches(0.8), top, Inches(1.2), Emu(60000))
        bar.fill.solid()
        bar.fill.fore_color.rgb = RGBColor(*RUST)
        bar.line.fill.background()

    first = deck.slides.add_slide(blank)
    text(first, Inches(0.8), Inches(2.4), W - Inches(1.6), Inches(1.4), [spec.get("title", "")], 44, bold=True)
    accent(first, Inches(3.75))
    if spec.get("subtitle"):
        text(first, Inches(0.8), Inches(3.95), W - Inches(1.6), Inches(1.2), [spec["subtitle"]], 22, MUTED)

    for item in spec.get("slides", []):
        slide = deck.slides.add_slide(blank)
        text(slide, Inches(0.8), Inches(0.55), W - Inches(1.6), Inches(1.0), [item.get("title", "")], 32, bold=True)
        accent(slide, Inches(1.5))
        image = item.get("image_path")
        body_width = (W / 2 - Inches(1.0)) if image else (W - Inches(1.6))
        bullets = [f"•  {b}" for b in item.get("bullets", [])]
        if bullets:
            frame = text(slide, Inches(0.8), Inches(1.9), body_width, H - Inches(2.6), bullets, 20)
            for p in frame.paragraphs:
                p.space_after = Pt(10)
        if image:
            pic = slide.shapes.add_picture(image, W / 2 + Inches(0.2), Inches(1.9), height=H - Inches(2.7))
            if pic.width > W / 2 - Inches(1.0):
                ratio = (W / 2 - Inches(1.0)) / pic.width
                pic.width, pic.height = int(pic.width * ratio), int(pic.height * ratio)
        if item.get("notes"):
            slide.notes_slide.notes_text_frame.text = str(item["notes"])
    deck.save(out)


NUMBER = re.compile(r"-?\d+(\.\d+)?")
PERCENT = re.compile(r"(-?\d+(\.\d+)?)%")
DATE = re.compile(r"\d{4}-\d{2}-\d{2}")
# DDE links and functions that reach outside the workbook, which a model could
# be talked into writing by a page it read.
UNSAFE_FORMULA = re.compile(r"\||\b(CALL|REGISTER|REGISTER\.ID|EXEC|WEBSERVICE|FILTERXML|HYPERLINK|RTD)\s*\(", re.I)


def xlsx(spec, out):
    import datetime

    from openpyxl import Workbook
    from openpyxl.cell.cell import ILLEGAL_CHARACTERS_RE
    from openpyxl.styles import Font, PatternFill
    from openpyxl.utils import get_column_letter

    book = Workbook()
    book.remove(book.active)
    used = set()
    for number, sheet in enumerate(spec.get("sheets", []), start=1):
        # Excel allows 31 characters and none of these in a sheet's name.
        name = re.sub(r"[\[\]:*?/\\]", " ", str(sheet.get("name") or f"Sheet{number}")).strip()[:31] or f"Sheet{number}"
        while name.lower() in used:
            name = f"{name[:28]} {number}"
        used.add(name.lower())
        ws = book.create_sheet(name)
        widths = {}
        for r, row in enumerate(sheet.get("rows", []), start=1):
            if not isinstance(row, list):
                continue
            for c, raw in enumerate(row, start=1):
                text = ILLEGAL_CHARACTERS_RE.sub("", str(raw if raw is not None else "")).strip()
                if not text:
                    continue
                target = ws.cell(row=r, column=c)
                if text.startswith("=") and len(text) > 1:
                    target.value = text
                    if UNSAFE_FORMULA.search(text):
                        target.data_type = "s"
                    widths[c] = max(widths.get(c, 0), 12)
                    continue
                if NUMBER.fullmatch(text):
                    target.value = float(text) if "." in text else int(text)
                elif PERCENT.fullmatch(text):
                    target.value = float(PERCENT.fullmatch(text).group(1)) / 100
                    target.number_format = "0.0%" if "." in text else "0%"
                elif DATE.fullmatch(text):
                    try:
                        target.value = datetime.date.fromisoformat(text)
                        target.number_format = "yyyy-mm-dd"
                    except ValueError:
                        target.value = text
                else:
                    target.value = text
                widths[c] = max(widths.get(c, 0), len(text))
        if sheet.get("header", True) and ws.max_row > 1:
            for item in ws[1]:
                item.font = Font(bold=True)
                item.fill = PatternFill("solid", fgColor="EDE9E1")
            ws.freeze_panes = "A2"
        for c, width in widths.items():
            ws.column_dimensions[get_column_letter(c)].width = min(max(width + 2, 8), 50)
    # No values are cached for formulas here, so the reader must work them out.
    book.calculation.fullCalcOnLoad = True
    book.save(out)


def main():
    spec = json.load(sys.stdin)
    kind = spec.get("kind")
    if kind == "docx":
        docx(spec, sys.argv[1])
    elif kind == "pptx":
        pptx(spec, sys.argv[1])
    elif kind == "xlsx":
        xlsx(spec, sys.argv[1])
    else:
        sys.exit(f"unknown kind {kind!r}")


if __name__ == "__main__":
    main()
