#!/usr/bin/env python3
"""Builds a .docx, .pptx or .xlsx from the outline dancho writes, and a PDF of
a document or deck when asked.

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
        fonts = style.element.rPr.rFonts
        fonts.set("{http://schemas.openxmlformats.org/wordprocessingml/2006/main}eastAsia", FONT)
        # A theme font outranks the named one, so headings came out in the template's font.
        for theme in ("asciiTheme", "hAnsiTheme", "eastAsiaTheme", "cstheme"):
            fonts.attrib.pop(f"{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{theme}", None)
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
    number_pages(doc)
    doc.save(out)


def number_pages(doc):
    """A centred PAGE field in the footer, unless the base document already has one."""
    from docx.enum.text import WD_ALIGN_PARAGRAPH
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn

    footer = doc.sections[-1].footer
    if not footer.is_linked_to_previous:
        return
    footer.is_linked_to_previous = False
    p = footer.paragraphs[0]
    p.alignment = WD_ALIGN_PARAGRAPH.CENTER
    # No cached result: reading the file back would take it for a footer saying "1".
    for tag, kind in (("w:fldChar", "begin"), ("w:instrText", " PAGE "), ("w:fldChar", "separate"), ("w:fldChar", "end")):
        part = OxmlElement(tag)
        if tag == "w:instrText":
            part.text = kind
        else:
            part.set(qn("w:fldCharType"), kind)
        p.add_run()._r.append(part)


# Arial Bold's advance widths in ems, rounded up, so a title is wrapped no
# tighter than PowerPoint or LibreOffice will wrap it.
NARROW = set("iljtfrI.,:;'!|()-[]")
WIDE = set("mwжмшщыюфMWЖМШЩЫЮФ")


def em(ch):
    if ch.isspace():
        return 0.28
    if ch in NARROW:
        return 0.33
    if ch in WIDE:
        return 0.96 if ch.isupper() else 0.87
    if ch.isdigit():
        return 0.56
    return 0.74 if ch.isupper() else 0.61


def wrapped(text, size, width):
    """How many lines `text` takes at `size` points in a box `width` inches wide."""
    room = width * 72 / size
    lines, used = 1, 0.0
    for word in str(text).split():
        w = sum(em(c) for c in word)
        if used and used + 0.28 + w > room:
            lines, used = lines + 1, 0.0
        while w > room:
            lines, w = lines + 1, w - room
        used += (0.28 if used else 0) + w
    return lines


# A text box's own margins, as python-pptx leaves them, and a line at single spacing.
INSET_X, INSET_Y, LEADING = 0.1, 0.05, 1.2


def fit_title(text, sizes, width):
    """The largest of `sizes` that holds `text` in two lines, or the smallest,
    and the box height in inches its lines take at that size."""
    for size in sizes:
        lines = wrapped(text, size, width - 2 * INSET_X)
        if lines <= 2:
            break
    return size, lines * size * LEADING / 72 + 2 * INSET_Y


def pptx(spec, out):
    from pptx import Presentation
    from pptx.dml.color import RGBColor
    from pptx.util import Emu, Inches, Pt

    deck = Presentation()
    deck.slide_width, deck.slide_height = Inches(13.333), Inches(7.5)
    W, H = deck.slide_width, deck.slide_height
    blank = deck.slide_layouts[6]
    margin = 0.8
    wide = W.inches - 2 * margin

    def text(slide, left, top, width, height, lines, size, color=INK, bold=False, name="text"):
        box = slide.shapes.add_textbox(left, top, width, height)
        box.name = name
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
        bar = slide.shapes.add_shape(1, Inches(margin), Inches(top), Inches(1.2), Emu(60000))
        bar.name = "accent"
        bar.fill.solid()
        bar.fill.fore_color.rgb = RGBColor(*RUST)
        bar.line.fill.background()

    # A title that wraps pushes the bar and what follows it down, rather than running into them.
    first = deck.slides.add_slide(blank)
    title = spec.get("title", "")
    size, tall = fit_title(title, (44, 40, 36, 32), wide)
    subtitle = [line for line in str(spec.get("subtitle") or "").splitlines() if line.strip()]
    # Lines past the first lift the title by half their height, so the block stays centred.
    top = max(0.8, 2.4 - (tall - 2 * INSET_Y - size * LEADING / 72) / 2)
    text(first, Inches(margin), Inches(top), Inches(wide), Inches(tall), [title], size, bold=True, name="title")
    accent(first, top + tall + 0.15)
    if subtitle:
        below = top + tall + 0.35
        text(first, Inches(margin), Inches(below), Inches(wide), Inches(max(1.2, 7.5 - below - 0.5)), subtitle, 22, MUTED)

    for item in spec.get("slides", []):
        slide = deck.slides.add_slide(blank)
        size, tall = fit_title(item.get("title", ""), (32, 28, 24), wide)
        text(slide, Inches(margin), Inches(0.55), Inches(wide), Inches(tall), [item.get("title", "")], size, bold=True, name="title")
        accent(slide, 0.55 + tall + 0.12)
        body = 0.55 + tall + 0.45
        image = item.get("image_path")
        body_width = (W / 2 - Inches(1.0)) if image else Inches(wide)
        bullets = [f"•  {b}" for b in item.get("bullets", [])]
        if bullets:
            frame = text(slide, Inches(margin), Inches(body), body_width, H - Inches(body + 0.7), bullets, 20)
            for p in frame.paragraphs:
                p.space_after = Pt(10)
        if image:
            pic = slide.shapes.add_picture(image, W / 2 + Inches(0.2), Inches(body), height=H - Inches(body + 0.8))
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


def to_pdf(out, kind, dest=None):
    """Writes a PDF of `out` to `dest`, by default beside it as `out`.pdf. A
    failure is printed, not raised: the file itself is made either way."""
    import os
    import shutil
    import subprocess
    import tempfile

    soffice = shutil.which("soffice") or shutil.which("libreoffice")
    if not soffice:
        print("pdf failed: LibreOffice is not installed", file=sys.stderr)
        return
    with tempfile.TemporaryDirectory(prefix="dancho-pdf-") as work:
        # LibreOffice picks its import filter by extension, and two conversions
        # sharing a profile wait on each other's lock.
        source = os.path.join(work, f"in.{kind}")
        shutil.copyfile(out, source)
        made = os.path.join(work, "in.pdf")
        if kind == "docx" and has_contents(source):
            helper = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pdf_indexed.py")
            system = os.path.join(sys.base_prefix, "bin", "python3")
            try:
                subprocess.run(
                    [system, helper, source, made, work, soffice],
                    capture_output=True, timeout=25, check=False,
                )
            except subprocess.TimeoutExpired:
                pass
            if os.path.exists(made):
                shutil.move(made, dest or out + ".pdf")
                return
        command = [
            soffice,
            "-env:UserInstallation=file://" + os.path.join(work, "profile"),
            "--headless",
            "--convert-to",
            "pdf",
            "--outdir",
            work,
            source,
        ]
        try:
            done = subprocess.run(command, capture_output=True, text=True, timeout=40, check=False)
        except subprocess.TimeoutExpired:
            print("pdf failed: LibreOffice took too long", file=sys.stderr)
            return
        if not os.path.exists(made):
            said = (done.stderr or done.stdout).strip().splitlines()
            print(f"pdf failed: {said[-1] if said else f'exit {done.returncode}'}", file=sys.stderr)
            return
        shutil.move(made, dest or out + ".pdf")


def manifest(path, kind):
    """What the finished file really holds, read back from it and not from the
    outline, so a reply says only what is there."""
    import zipfile

    with zipfile.ZipFile(path) as z:
        names = z.namelist()

        def xml(*prefixes):
            return b"".join(z.read(n) for n in names if n.endswith(".xml") and n.startswith(prefixes))

        charts = sum(1 for n in names if re.fullmatch(r"(word|ppt|xl)/charts/chart\d*\.xml", n))
        if kind == "docx":
            body = xml("word/document.xml")
            return {
                "kind": kind,
                "page_numbers": b" PAGE " in xml("word/footer", "word/header"),
                "contents": b" TOC " in body,
                "charts": charts,
                "pictures": body.count(b"<pic:pic"),
                "tables": body.count(b"<w:tbl>"),
            }
        if kind == "pptx":
            slides = xml("ppt/slides/slide")
            return {
                "kind": kind,
                "slides": len([n for n in names if re.fullmatch(r"ppt/slides/slide\d+\.xml", n)]),
                "slide_numbers": b'type="slidenum"' in slides or b'type="sldNum"' in slides,
                "charts": charts,
                "pictures": slides.count(b"<p:pic>"),
                "tables": slides.count(b"<a:tbl>"),
            }
        return {"kind": kind, "sheets": xml("xl/workbook.xml").count(b"<sheet "), "charts": charts}


def has_contents(docx_path):
    """Whether a .docx holds a TOC field, which only an index update fills in."""
    import zipfile

    try:
        with zipfile.ZipFile(docx_path) as z:
            return b" TOC " in z.read("word/document.xml")
    except (KeyError, zipfile.BadZipFile):
        return False


def main():
    spec = json.load(sys.stdin)
    kind = spec.get("kind")
    if kind == "docx":
        docx(spec, sys.argv[1])
    elif kind == "pptx":
        pptx(spec, sys.argv[1])
    elif kind == "xlsx":
        xlsx(spec, sys.argv[1])
    elif kind == "pdf":
        # A reply the browser already wrote as .docx, maths as OMML, which needs libreoffice-math.
        to_pdf(spec["source"], "docx", sys.argv[1])
        return
    else:
        sys.exit(f"unknown kind {kind!r}")
    if spec.get("pdf") and kind in ("docx", "pptx"):
        to_pdf(sys.argv[1], kind)
    # The last line of stdout, for the server to tell the model what the file holds.
    print(json.dumps(manifest(sys.argv[1], kind)))


if __name__ == "__main__":
    main()
