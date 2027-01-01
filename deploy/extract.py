#!/usr/bin/env python3
"""Prints the text of a PDF, Word, PowerPoint, Excel, OpenDocument or CSV file, or of a photo
added to a project, for dancho to read.

argv[1] is the file, argv[2] its media type. Text goes to stdout; nothing is
written anywhere else. argv[3] is `ocr` when a project is reading the file in
the background: pages are printed as they are read, a page with no real text
layer is OCR'd (Bulgarian and English), and a page that still cannot be read
is marked `[page N: no text]` instead of being dropped. A page worth showing to
a vision model, for its figures or for maths drawn rather than written, is
followed by `[look: figure, maths]`, which the server takes off. A Word file has
no pages, so each picture in it is marked `[picture N]` where it stands.

`extract.py FILE TYPE render DIR 3,7,12` writes those pages (or slides, or a Word
file's pictures) as `DIR/3.png` and so on (a photo as `DIR/1.jpg`), for the server
to show to that model.
"""

import re
import subprocess
import sys
from collections import Counter

PDF = "application/pdf"
DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
PPTX = "application/vnd.openxmlformats-officedocument.presentationml.presentation"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
CSV = "text/csv"
XLS = "application/vnd.ms-excel"
ODS = "application/vnd.oasis.opendocument.spreadsheet"
OLE = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"
IMAGES = ("image/jpeg", "image/png", "image/webp")
TXT = "text/plain"
MD = "text/markdown"
HTML = "text/html"
EPUB = "application/epub+zip"
ODT = "application/vnd.oasis.opendocument.text"
ODP = "application/vnd.oasis.opendocument.presentation"
RTF = "application/rtf"
DOC = "application/msword"
PPT = "application/vnd.ms-powerpoint"
# LibreOffice opening a legacy file; a cold start alone takes a few seconds.
OFFICE_SECONDS = 50
# A text file above this is a dump or a log, not something to read.
MAX_TEXT_BYTES = 50_000_000
# The first line of a figure's caption, as textbooks in English and Bulgarian print it.
CAPTION = re.compile(r"^(figure|fig\.|фигура|фиг\.|графика|диаграма|схема|chart|diagram)\s*\d", re.IGNORECASE)
# The server keeps far less than this; a huge sheet only needs to stop early.
MAX_CHARS = 2_000_000
# One OCR'd page. The server also stops the whole read if nothing arrives.
PAGE_SECONDS = 90
# A short heading under a figure is not a text layer worth trusting.
MIN_LETTERS = 30
# Icons and logos are not pages of text. A slide's pictures are few.
MAX_IMAGES = 4
MAX_TABLE_PATHS = 1500
# Delimiter pieces (⎛ ⎝ ⎡ ⎣ ...) that tall brackets are built from, and operators
# that are drawn large. Fraction bars and root signs are drawn as lines.
BRACKET_PIECES = frozenset(chr(c) for c in range(0x239B, 0x23B0))
BIG_OPERATORS = frozenset("∫∑∏∮")
# The longest side of a page shown to a vision model; larger is only resized away.
LOOK_PIXELS = 1568
# A picture in a Word file smaller than 1.5 cm a side is an icon, a bullet or a logo.
MIN_PICTURE_EMU = 540_000
_LANGS = None


def letters(text):
    return sum(ch.isalpha() for ch in text)


def sparse(text):
    """Too little real text to trust: a scan, a figure, or encoding garbage."""
    count = letters(text)
    if count < MIN_LETTERS:
        return True
    compact = "".join(text.split())
    return not compact or count / len(compact) < 0.2


def ocr_langs():
    global _LANGS
    if _LANGS is not None:
        return _LANGS
    try:
        listed = subprocess.run(
            ["tesseract", "--list-langs"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        _LANGS = ""
        return _LANGS
    have = set(listed.stdout.split()) | set(listed.stderr.split())
    _LANGS = "+".join(lang for lang in ("bul", "eng") if lang in have)
    return _LANGS


def ocr_bytes(blob):
    """Text in a page image, or empty when OCR is missing, slow or useless."""
    langs = ocr_langs()
    if not langs or not blob:
        return ""
    try:
        proc = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", langs, "--psm", "6"],
            input=blob,
            capture_output=True,
            timeout=PAGE_SECONDS,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return ""
    if proc.returncode != 0:
        return ""
    return proc.stdout.decode("utf-8", "replace").strip()


def from_images(text, blobs):
    """OCR when the text layer is thin. Keep the text layer if OCR finds less."""
    found = "\n".join(part for part in (ocr_bytes(blob) for blob in blobs[:MAX_IMAGES]) if part).strip()
    # A short heading is still text. Noise of a few marks is not.
    if letters(found) >= max(8, letters(text)) and letters(found) >= letters(text):
        body = text.strip()
        return "ocr", f"{body}\n{found}".strip() if body else found
    if letters(text) > 0:
        return "text", text.strip()
    return "empty", ""


def emit(label, number, kind, body, printed=None, look=()):
    notes = {"ocr": ["ocr"], "empty": ["no text"]}.get(kind, [])
    if printed:
        notes.append(f"p. {printed}")
    head = f"[{label} {number}: {', '.join(notes)}]" if notes else f"[{label} {number}]"
    sys.stdout.write(head + "\n")
    if look:
        sys.stdout.write(f"[look: {', '.join(look)}]\n")
    body = (body or "").strip()
    if body:
        sys.stdout.write(body + "\n")
    sys.stdout.write("\n")
    sys.stdout.flush()


def render_png(page):
    """A page as PNG, capped so a poster does not become a giant pixmap."""
    import fitz

    zoom = 200 / 72
    if page.rect.width * zoom > 2500:
        zoom = 2500 / max(page.rect.width, 1)
    pix = page.get_pixmap(matrix=fitz.Matrix(zoom, zoom), alpha=False)
    return pix.tobytes("png")


def pdf(path, ocr=False):
    if ocr:
        pdf_pages(path)
        return ""
    from pypdf import PdfReader

    reader = PdfReader(path)
    pages = []
    for number, page in enumerate(reader.pages, start=1):
        text = (page.extract_text() or "").strip()
        if text:
            pages.append(f"[page {number}]\n{text}")
    return "\n\n".join(pages)


def pdf_pages(path):
    """Every page, as it is read. Empty and scanned pages are not skipped."""
    try:
        import fitz
    except ImportError:
        pdf_pages_pypdf(path)
        return
    # The table finder otherwise prints a tip to stdout, which is the text.
    getattr(fitz, "no_recommend_layout", lambda: None)()
    doc = fitz.open(path)
    try:
        sys.stdout.write(f"[file pages={doc.page_count}]\n")
        sys.stdout.flush()
        plain = [doc[index].get_text("text") or "" for index in range(doc.page_count)]
        printed = printed_pages(doc, plain)
        running = running_lines(plain)
        headings = toc_headings(doc)
        # Bookmarks often stop at sections; the subsections under them are
        # found by type size, one level further down.
        below = min(6, max(level for marks in headings.values() for level, _ in marks) + 1) if headings else 0
        for index in range(doc.page_count):
            page = doc[index]
            text = page_text(page, running, headings.get(index + 1), not headings, below)
            if sparse(text):
                kind, body = from_images(text, [render_png(page)])
            else:
                kind, body = "text", text
            emit("page", index + 1, kind, body, printed.get(index), page_look(page))
    finally:
        doc.close()


def page_look(page):
    """What a vision model could add to this page's text."""
    look = []
    if has_figure(page):
        look.append("figure")
    if has_drawn_maths(page):
        look.append("maths")
    return look


def has_figure(page):
    """Pictures over a few percent of the page. Icons are smaller; a scan is
    the whole page, and OCR has read it."""
    import fitz

    area = page.rect.width * page.rect.height
    covered = 0
    for info in page.get_image_info():
        rect = fitz.Rect(info["bbox"]) & page.rect
        if rect.width >= 60 and rect.height >= 40:
            covered += rect.width * rect.height
    return 0.04 * area <= covered <= 0.85 * area


def has_drawn_maths(page):
    """Fractions and roots drawn as lines over text, or brackets built from
    pieces: the layout that page text loses."""
    spans = []
    pieces = big = 0
    for block in page.get_text("dict", flags=0)["blocks"]:
        for line in block.get("lines", []):
            for span in line["spans"]:
                if span["text"].strip():
                    spans.append(span["bbox"])
                    pieces += sum(ch in BRACKET_PIECES for ch in span["text"])
                    big += sum(ch in BIG_OPERATORS for ch in span["text"])
    if big or pieces >= 4:
        return True
    bars = 0
    for drawing in page.get_cdrawings():
        for item in drawing.get("items", ()):
            if item[0] != "l":
                continue
            (ax, ay), (bx, by) = item[1], item[2]
            if abs(ay - by) > 0.5 or not 3 <= abs(ax - bx) <= 160:
                continue
            x0, x1 = min(ax, bx), max(ax, bx)
            # A rule with text just under it, as a fraction or a root has.
            if any(ay - 2 <= top <= ay + 4 and left < x1 and right > x0 for left, top, right, _ in spans):
                bars += 1
                if bars >= 2:
                    return True
    return False


def printed_pages(doc, plain):
    """The page number printed on each page, by index, where it is not the
    page's place in the file: a book's page 35 is often the PDF's page 55."""
    if doc.get_page_labels():
        labels = {}
        for index in range(doc.page_count):
            label = clean_label(doc[index].get_label())
            if label and label != str(index + 1):
                labels[index] = label
        return labels
    # Without labels, the number in a running header or footer, where most
    # pages agree on how far it is from the page's place in the file.
    found = [edge_numbers(text) for text in plain]
    offsets = Counter(index + 1 - n for index, numbers in enumerate(found) for n in numbers)
    if not offsets:
        return {}
    offset, votes = offsets.most_common(1)[0]
    if offset <= 0 or votes < max(3, doc.page_count // 4):
        return {}
    first = next(index for index, numbers in enumerate(found) if index + 1 - offset in numbers)
    return {index: str(index + 1 - offset) for index in range(first, doc.page_count)}


def edge_lines(text):
    """A page's first and last lines, where running headers, footers and page numbers sit."""
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    return lines[:2] + lines[-3:]


def edge_numbers(text):
    numbers = set()
    for line in edge_lines(text):
        words = line.split()
        for word in (words[0], words[-1]):
            if word.isdigit() and len(word) <= 4:
                numbers.add(int(word))
    return numbers


def same_line(line):
    """A running line with its page and chapter numbers taken out."""
    return re.sub(r"\d+", "#", " ".join(line.split()))


def running_lines(plain):
    """Headers and footers: edge lines that recur with only their numbers
    changed, or that recur on a third of the pages, such as a publisher's notice."""
    counts = Counter()
    for text in plain:
        counts.update({same_line(line) for line in edge_lines(text)})
    common = max(3, len(plain) * 0.3)
    return {
        line
        for line, count in counts.items()
        if count >= 3 and len(line) <= 80 and ("#" in line or count >= common)
    }


def toc_headings(doc):
    """The bookmarks as (level, title) by the page they start on."""
    headings = {}
    for level, title, page in doc.get_toc(simple=True):
        title = " ".join(title.split())
        if title and page >= 1:
            headings.setdefault(page, []).append((min(level, 6), title))
    return headings


def page_text(page, running, headings, sized, below=0):
    """A page as Markdown: tables as tables where they stand, headings marked
    from the bookmarks (or, with none, from the type size), and the running
    header and footer left out."""
    tables = find_tables(page)
    data = page.get_text("dict", flags=0)
    body_size = common_size(data)
    top, bottom = page.rect.height * 0.1, page.rect.height * 0.9
    out, placed, dropped = [], set(), []
    heading_block = None
    for block in data["blocks"]:
        if block.get("type") != 0:
            continue
        inside = next((i for i, (rect, _) in enumerate(tables) if centre_in(block["bbox"], rect)), None)
        if inside is not None:
            if inside not in placed:
                placed.add(inside)
                # A header row drawn above the ruled cells is read as text first.
                header = {cell.strip() for cell in tables[inside][1].split("\n", 1)[0].split("|")}
                while out and out[-1].strip() in header - {""}:
                    out.pop()
                out.append(tables[inside][1])
            continue
        for number, line in enumerate(block["lines"]):
            text = "".join(span["text"] for span in line["spans"]).strip()
            if not text:
                continue
            if number == 0 and CAPTION.match(text):
                text = f"[figure] {text}"
            edge = line["bbox"][1] < top or line["bbox"][3] > bottom
            if edge and same_line(text) in running:
                dropped.append(text)
                continue
            size = max(span["size"] for span in line["spans"])
            if sized and body_size and len(text) <= 100 and letters(text) >= 3:
                if size >= body_size * 1.6:
                    text = f"# {text}"
                elif size >= body_size * 1.25:
                    text = f"## {text}"
            elif below and body_size and subheading(text) and wording_size(line) >= body_size * 1.4:
                # A heading too long for one line goes on in the next one of the block.
                if number > 0 and out and out[-1].startswith("#" * below + " ") and heading_block == id(block):
                    out[-1] += " " + text
                    continue
                text = "#" * below + " " + text
                heading_block = id(block)
            out.append(text)
    out.extend(table for i, (_, table) in enumerate(tables) if i not in placed)
    # A page that is nothing but such a line is a page of its own.
    out = out or dropped
    return mark_headings("\n".join(out).splitlines(), headings or []).strip()


def subheading(text):
    """Short enough for a heading, and words rather than a displayed equation."""
    return len(text) <= 100 and letters(text) >= 4 and "=" not in text


def wording_size(line):
    """The type size of a line's words, not of a large symbol such as an integral sign among them."""
    sizes = Counter()
    for span in line["spans"]:
        sizes[span["size"]] += letters(span["text"])
    return sizes.most_common(1)[0][0] if sizes else 0


def find_tables(page):
    # A page of plotted curves has thousands of paths, which the table finder
    # takes seconds over and reads as grids; ruled tables need far fewer.
    paths = sum(len(d.get("items", ())) for d in page.get_cdrawings())
    if not 4 <= paths <= MAX_TABLE_PATHS:
        return []
    try:
        found = page.find_tables().tables
    except Exception:  # noqa: BLE001 - a table finder bug must not lose the page
        return []
    tables = []
    for table in found:
        try:
            markdown = table.to_markdown().strip()
        except Exception:  # noqa: BLE001
            continue
        if markdown.count("\n") >= 2:
            tables.append((table.bbox, markdown))
    return tables


def centre_in(bbox, rect):
    x, y = (bbox[0] + bbox[2]) / 2, (bbox[1] + bbox[3]) / 2
    return rect[0] <= x <= rect[2] and rect[1] <= y <= rect[3]


def common_size(data):
    sizes = Counter()
    for block in data["blocks"]:
        for line in block.get("lines", []):
            for span in line["spans"]:
                sizes[round(span["size"], 1)] += len(span["text"].strip())
    return sizes.most_common(1)[0][0] if sizes else 0


def mark_headings(lines, headings):
    """Each bookmark's title made a heading where it stands on its page, or
    put at the top when the page words it differently."""
    top = []
    for level, title in headings:
        want = squeeze(title)
        for i, line in enumerate(lines):
            got = squeeze(line.lstrip("#"))
            if got and len(got) >= min(8, len(want)) and want.startswith(got):
                end = i + 1
                while end < len(lines) and squeeze(lines[end]) and want.startswith(
                    got + squeeze(lines[end])
                ):
                    got += squeeze(lines[end])
                    end += 1
                lines[i:end] = ["#" * level + " " + title]
                break
        else:
            top.append("#" * level + " " + title)
    return "\n".join(top + lines)


def squeeze(text):
    """Letters and digits only, so "4.1 | Related Rates" is the bookmark "4.1. Related Rates"."""
    return "".join(ch for ch in text.lower() if ch.isalnum())


def clean_label(label):
    # The label goes inside a `[page N: p. L]` marker.
    return " ".join((label or "").replace(",", " ").replace("]", " ").replace("[", " ").split())


def pdf_pages_pypdf(path):
    """Without PyMuPDF a scan cannot be OCR'd, but its pages are still named."""
    from pypdf import PdfReader

    reader = PdfReader(path)
    sys.stdout.write(f"[file pages={len(reader.pages)}]\n")
    sys.stdout.flush()
    for number, page in enumerate(reader.pages, start=1):
        text = (page.extract_text() or "").strip()
        emit("page", number, "empty" if sparse(text) else "text", "" if sparse(text) else text)


def docx(path, ocr=False, pictures=False):
    text = docx_text(path, pictures)
    if not (ocr and sparse(text)):
        return text
    kind, body = from_images(text, docx_images(path))
    sys.stdout.write("[file pages=1]\n")
    emit("page", 1, kind, body)
    return ""


W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
WP = "{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}"
BLIP = "{http://schemas.openxmlformats.org/drawingml/2006/main}blip"
EMBED = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}embed"


def docx_text(path, pictures=False):
    """Paragraphs and tables in the order they stand, equations as LaTeX where
    they are written, text boxes and the alt text of pictures where they are anchored, the page header first and the
    footer and footnotes at the end. With `pictures`, each picture worth
    describing is marked `[picture N]` after the block that holds it."""
    from docx import Document
    from docx.table import Table
    from docx.text.paragraph import Paragraph

    import omml

    doc = Document(path)
    omml.write_out(doc.element)
    numbers = {rid: n for n, rid in enumerate(docx_picture_ids(doc), start=1)} if pictures else {}
    header, footer = docx_running(doc)
    lines = [f"Header: {line}" for line in header]
    for child in doc.element.body.iterchildren():
        if child.tag == f"{W}p":
            lines.extend(docx_paragraph(Paragraph(child, doc)))
        elif child.tag == f"{W}tbl":
            lines.append(markdown_table(docx_rows(Table(child, doc))))
        for rid in docx_pictures(doc, child) if numbers else ():
            # The same picture drawn twice is described once.
            number = numbers.pop(rid, None)
            if number is not None:
                lines.append(f"[picture {number}]")
    lines.extend(f"Footer: {line}" for line in footer)
    notes = docx_footnotes(doc)
    if notes:
        lines.append("Footnotes:")
        lines.extend(notes)
    return "\n".join(line for line in lines if line)


def docx_running(doc):
    """The distinct lines of every section's headers and footers, which Word
    repeats on each page; once is enough."""
    import omml

    found = {"header": [], "footer": []}
    for section in doc.sections:
        for kind in found:
            for part in (getattr(section, kind), getattr(section, f"first_page_{kind}"), getattr(section, f"even_page_{kind}")):
                if part.is_linked_to_previous and part is not getattr(section, kind):
                    continue
                omml.write_out(part._element)
                for line in [para.text for para in part.paragraphs] + [cell.text for table in part.tables for row in table.rows for cell in row.cells]:
                    line = " ".join(line.split())
                    if line and line not in found[kind]:
                        found[kind].append(line)
    return found["header"], found["footer"]


def docx_paragraph(p):
    lines = []
    text = p.text.strip()
    if text:
        style = p.style.name if p.style is not None else ""
        if style == "Title":
            lines.append(f"# {text}")
        elif style.startswith("Heading "):
            level = style.removeprefix("Heading ")
            lines.append("#" * (int(level) + 1 if level.isdigit() else 2) + f" {text}")
        elif style.startswith("List"):
            lines.append(f"- {text}")
        else:
            lines.append(text)
    for box in p._p.iter(f"{W}txbxContent"):
        for para in box.iter(f"{W}p"):
            boxed = "".join(t.text or "" for t in para.iter(f"{W}t")).strip()
            if boxed:
                lines.append(boxed)
    for pic in p._p.iter("{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}docPr"):
        alt = " ".join((pic.get("descr") or pic.get("title") or "").split())
        if alt:
            lines.append(f"[image: {alt}]")
    return lines


def docx_rows(table):
    rows = []
    for row in table.rows:
        cells, last = [], None
        for c in row.cells:
            # A merged cell comes back once for each column it spans.
            if c._tc is last:
                continue
            last = c._tc
            cells.append(c.text)
        rows.append(cells)
    return rows


def docx_footnotes(doc):
    from docx.oxml import parse_xml

    import omml

    for rel in doc.part.rels.values():
        if rel.reltype.endswith("/footnotes"):
            root = parse_xml(rel.target_part.blob)
            omml.write_out(root)
            notes = []
            for note in root.iter(f"{W}footnote"):
                if note.get(f"{W}type") in ("separator", "continuationSeparator"):
                    continue
                text = " ".join("".join(t.text or "" for t in note.iter(f"{W}t")).split())
                if text:
                    notes.append(f"[^{note.get(f'{W}id')}] {text}")
            return notes
    return []


def markdown_table(rows):
    """Rows of cell text as a Markdown table, the first row as its header."""
    rows = [[" ".join((c or "").split()).replace("|", "/") for c in row] for row in rows]
    rows = [row for row in rows if any(row)]
    if not rows:
        return ""
    width = max(len(row) for row in rows)
    rows = [row + [""] * (width - len(row)) for row in rows]
    lines = ["| " + " | ".join(row) + " |" for row in rows]
    lines.insert(1, "|" + "---|" * width)
    return "\n".join(lines)


def docx_images(path):
    from docx import Document

    blobs = []
    for rel in Document(path).part.rels.values():
        if "image" in rel.reltype and len(blobs) < MAX_IMAGES:
            blobs.append(rel.target_part.blob)
    return blobs


def docx_pictures(doc, element):
    """The relationship ids of the pictures drawn in `element`, in order,
    leaving out icons."""
    found = []
    for drawing in element.iter(f"{W}drawing"):
        extent = next(drawing.iter(f"{WP}extent"), None)
        if extent is None or min(int(extent.get("cx", 0)), int(extent.get("cy", 0))) < MIN_PICTURE_EMU:
            continue
        blip = next(drawing.iter(BLIP), None)
        rid = blip.get(EMBED) if blip is not None else None
        if rid in doc.part.related_parts and rid not in found:
            found.append(rid)
    return found


def docx_picture_ids(doc):
    """The pictures of the body, in the order `[picture N]` numbers them from 1."""
    ids = []
    for child in doc.element.body.iterchildren():
        ids.extend(rid for rid in docx_pictures(doc, child) if rid not in ids)
    return ids


def docx_render(path, out_dir, numbers):
    """A Word file's pictures as `out_dir/N.png` (a JPEG kept as `N.jpg`). One
    PyMuPDF cannot draw, as a Windows metafile, is left out."""
    import os

    import fitz
    from docx import Document

    doc = Document(path)
    ids = docx_picture_ids(doc)
    for number in numbers:
        if not 1 <= number <= len(ids):
            continue
        part = doc.part.related_parts[ids[number - 1]]
        kind = part.content_type.split("/")[-1]
        try:
            picture = fitz.open(stream=part.blob, filetype=kind)
            page = picture[0]
        except Exception:  # noqa: BLE001 - PyMuPDF has its own errors for formats it lacks
            continue
        zoom = min(1.0, LOOK_PIXELS / max(page.rect.width, page.rect.height, 1))
        pix = page.get_pixmap(matrix=fitz.Matrix(zoom, zoom), alpha=False)
        jpeg = kind in ("jpeg", "jpg")
        target = os.path.join(out_dir, f"{number}.{'jpg' if jpeg else 'png'}")
        if jpeg:
            with open(target, "wb") as f:
                f.write(pix.tobytes("jpg", jpg_quality=85))
        else:
            pix.save(target)
        picture.close()
        sys.stdout.write(target + "\n")


def pptx(path, ocr=False):
    from pptx import Presentation
    from pptx.enum.shapes import MSO_SHAPE_TYPE

    prs = Presentation(path)
    if ocr:
        sys.stdout.write(f"[file pages={len(prs.slides)}]\n")
        sys.stdout.flush()
    slides = []
    for number, slide in enumerate(prs.slides, start=1):
        lines = []
        title = slide.shapes.title
        if title is not None and title.has_text_frame and title.text_frame.text.strip():
            lines.append("## " + " ".join(title.text_frame.text.split()))
        for shape in shapes_of(slide.shapes):
            if title is not None and shape.shape_id == title.shape_id:
                continue
            lines.extend(shape_lines(shape))
        if slide.has_notes_slide and slide.notes_slide.notes_text_frame.text.strip():
            lines.append("Notes: " + slide.notes_slide.notes_text_frame.text.strip())
        text = "\n".join(lines).strip()
        pictures = [shape for shape in shapes_of(slide.shapes) if shape.shape_type == MSO_SHAPE_TYPE.PICTURE]
        look = ["figure"] if slide_has_figure(prs, pictures) else []
        if ocr and sparse(text):
            kind, body = from_images(text, [shape.image.blob for shape in pictures])
            emit("slide", number, kind, body, look=look)
            continue
        block = f"[slide {number}]" + (f"\n{text}" if text else "")
        slides.append(block)
        if ocr:
            emit("slide", number, "text" if text else "empty", text, look=look)
    if ocr:
        return ""
    return "\n\n".join(slides)


def slide_has_figure(prs, pictures):
    area = (prs.slide_width or 1) * (prs.slide_height or 1)
    return sum((p.width or 0) * (p.height or 0) for p in pictures) >= 0.04 * area


def shapes_of(shapes):
    """Every shape on a slide, with the ones inside groups, in order."""
    from pptx.enum.shapes import MSO_SHAPE_TYPE

    for shape in shapes:
        if shape.shape_type == MSO_SHAPE_TYPE.GROUP:
            yield from shapes_of(shape.shapes)
        else:
            yield shape


def shape_lines(shape):
    from pptx.enum.shapes import MSO_SHAPE_TYPE

    if shape.has_text_frame and shape.text_frame.text.strip():
        return [shape.text_frame.text.strip()]
    if getattr(shape, "has_table", False) and shape.has_table:
        rows = [[c.text for c in row.cells] for row in shape.table.rows]
        return [markdown_table(rows)]
    if getattr(shape, "has_chart", False) and shape.has_chart:
        return chart_lines(shape.chart)
    if shape.shape_type == MSO_SHAPE_TYPE.PICTURE:
        alt = " ".join((shape._element._nvXxPr.cNvPr.get("descr") or "").split())
        return [f"[image: {alt}]"] if alt else []
    return []


def chart_lines(chart):
    """A chart's title and its data as a table, a column per series."""
    lines = []
    if chart.has_title and chart.chart_title.has_text_frame:
        name = " ".join(chart.chart_title.text_frame.text.split())
        if name:
            lines.append(f"Chart: {name}")
    for plot in chart.plots:
        series = list(plot.series)
        if not series:
            continue
        categories = [str(c) for c in plot.categories]
        values = [list(s.values) for s in series]
        rows = [["", *[s.name or f"Series {i + 1}" for i, s in enumerate(series)]]]
        for i in range(max(len(categories), *(len(v) for v in values))):
            label = categories[i] if i < len(categories) else str(i + 1)
            rows.append([label, *[cell(v[i]) if i < len(v) else "" for v in values]])
        lines.append(markdown_table(rows))
    return lines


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
    `numbered` rows come as (row number, cells), for sheets that skip empty ones.
    A column empty all the way down is left out; the letters still name the rest."""
    from openpyxl.utils import get_column_letter

    kept, used, size = [], set(), 0
    for number, row in rows if numbered else enumerate(rows, start=1):
        cells = [cell(v) for v in row]
        while cells and not cells[-1]:
            cells.pop()
        if not cells:
            continue
        used.update(i for i, c in enumerate(cells) if c)
        kept.append((number, cells))
        size += sum(len(c) for c in cells if c) + 8
        if size > MAX_CHARS:
            break
    if not kept:
        return ""
    columns = sorted(used)
    header = "  | " + " | ".join(get_column_letter(i + 1) for i in columns)
    lines = [f"{number} | " + " | ".join(cells[i] for i in columns if i < len(cells)) for number, cells in kept]
    return "\n".join([header, *lines])


def mislabelled(path):
    """Banks save old binary, XML or HTML tables under .xlsx. A real .xlsx is a
    zip; anything else goes to the reader that sorts these out by content."""
    import zipfile

    return None if zipfile.is_zipfile(path) else xls(path)


def xlsx(path):
    from openpyxl import load_workbook

    wrong = mislabelled(path)
    if wrong is not None:
        return wrong

    # Formulas and the values Excel last computed for them are kept apart. Given a
    # path, openpyxl refuses any name not ending .xlsx, and stored uploads have none.
    try:
        values = load_workbook(open(path, "rb"), read_only=True, data_only=True)
        formulas = load_workbook(open(path, "rb"), read_only=True, data_only=False)
    except Exception:
        # Strict or hand-made packages whose styles openpyxl rejects still hold cells.
        return xlsx_bare(path)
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


def xlsx_bare(path):
    """The cell values of an .xlsx read straight from its XML, ignoring styles."""
    import zipfile
    from xml.etree import ElementTree

    def local(el):
        return el.tag.rpartition("}")[2]

    def column(ref):
        number = 0
        for ch in ref:
            if not ch.isalpha():
                break
            number = number * 26 + ord(ch.upper()) - 64
        return number - 1

    with zipfile.ZipFile(path) as z:
        names = z.namelist()

        def tree(name):
            return ElementTree.fromstring(z.read(name))

        strings = []
        if "xl/sharedStrings.xml" in names:
            strings = ["".join(t.text or "" for t in si.iter() if local(t) == "t") for si in tree("xl/sharedStrings.xml") if local(si) == "si"]
        titles = [e.get("name") for e in tree("xl/workbook.xml").iter() if local(e) == "sheet"]
        parts = sorted(
            (n for n in names if n.startswith("xl/worksheets/") and n.endswith(".xml")),
            key=lambda n: [int(x) if x.isdigit() else x for x in re.split(r"(\d+)", n)],
        )
        sheets = []
        for number, part in enumerate(parts, start=1):
            rows = []
            for row in tree(part).iter():
                if local(row) != "row":
                    continue
                cells = []
                for c in row:
                    if local(c) != "c":
                        continue
                    kind = c.get("t")
                    value = next((v for v in c if local(v) == "v"), None)
                    if kind == "inlineStr":
                        text = "".join(t.text or "" for t in c.iter() if local(t) == "t")
                    elif value is None or value.text is None:
                        text = ""
                    elif kind == "s":
                        text = strings[int(value.text)]
                    else:
                        text = value.text
                    index = column(c.get("r") or "") if c.get("r") else len(cells)
                    cells.extend([""] * (index - len(cells)))
                    cells.append(text)
                rows.append(cells)
            title = titles[number - 1] if number <= len(titles) else number
            sheets.append(f"[sheet {number}: {title}]\n{grid(rows)}")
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
    if raw.startswith(b"PK"):
        import zipfile

        with zipfile.ZipFile(path) as z:
            return ods(path) if "content.xml" in z.namelist() else xlsx(path)
    text = decoded(raw)
    if "urn:schemas-microsoft-com:office:spreadsheet" in text[:5000]:
        return spreadsheet_xml(raw, text)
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


def spreadsheet_xml(raw, text):
    from xml.etree import ElementTree

    ss = "{urn:schemas-microsoft-com:office:spreadsheet}"
    try:
        # Bytes, so the encoding the file declares (often windows-1251) is honoured.
        root = ElementTree.fromstring(raw)
    except ElementTree.ParseError:
        root = ElementTree.fromstring(re.sub(r"^\s*<\?xml[^>]*\?>", "", text).encode("utf-8"))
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


def image(path):
    """A photo of a handout or a whiteboard, as one OCR'd page."""
    sys.stdout.write("[file pages=1]\n")
    sys.stdout.flush()
    with open(path, "rb") as f:
        found = ocr_bytes(f.read())
    read = letters(found) >= 8
    emit("page", 1, "ocr" if read else "empty", found if read else "", look=["figure"])
    return ""


def to_pdf(src, dst):
    # A photo as a one-page PDF, so a project reads it like a scan.
    import fitz

    src_doc = fitz.open(src)
    pdf = fitz.open("pdf", src_doc.convert_to_pdf())
    pdf.save(dst)
    pdf.close()
    src_doc.close()


def render(path, media_type, out_dir, pages):
    """The pages (slides for a deck, the pictures of a Word file, the photo itself for an image) as PNGs
    for a vision model, each `out_dir/N.png`, and their paths printed."""
    import os
    import shutil
    import tempfile

    import fitz

    if media_type == DOCX:
        docx_render(path, out_dir, pages)
        return
    with tempfile.TemporaryDirectory(prefix="dancho-look-") as tmp:
        source = path
        if media_type in (PPTX, PPT):
            soffice = shutil.which("soffice") or shutil.which("libreoffice")
            if not soffice:
                sys.exit("LibreOffice is not installed, so slides cannot be drawn")
            # LibreOffice picks its import filter by extension, and a stored file has none.
            deck = os.path.join(tmp, "in.pptx" if media_type == PPTX else "in.ppt")
            shutil.copyfile(path, deck)
            subprocess.run(
                [soffice, "-env:UserInstallation=file://" + os.path.join(tmp, "profile"), "--headless", "--convert-to", "pdf", "--outdir", tmp, deck],
                capture_output=True,
                timeout=240,
                check=False,
            )
            source = os.path.join(tmp, "in.pdf")
            if not os.path.exists(source):
                sys.exit("the deck could not be turned into pages")
        if media_type in IMAGES:
            # A stored photo has no extension to tell PyMuPDF what it is.
            with open(path, "rb") as f:
                doc = fitz.open(stream=f.read(), filetype=media_type.split("/")[1])
        else:
            doc = fitz.open(source)
        try:
            for number in pages:
                if not 1 <= number <= doc.page_count:
                    continue
                page = doc[number - 1]
                zoom = LOOK_PIXELS / max(page.rect.width, page.rect.height, 1)
                pix = page.get_pixmap(matrix=fitz.Matrix(zoom, zoom), alpha=False)
                # A photo as PNG can pass the 5 MB a vision model takes.
                if media_type in IMAGES:
                    target = os.path.join(out_dir, f"{number}.jpg")
                    with open(target, "wb") as f:
                        f.write(pix.tobytes("jpg", jpg_quality=85))
                else:
                    target = os.path.join(out_dir, f"{number}.png")
                    pix.save(target)
                sys.stdout.write(target + "\n")
        finally:
            doc.close()


def plain(path):
    """Text and Markdown as they are, in UTF-8 or Windows-1251."""
    with open(path, "rb") as f:
        raw = f.read(MAX_TEXT_BYTES)
    return decoded(raw).replace("\r\n", "\n").replace("\r", "\n")


class Readable:
    """HTML as Markdown-ish text: headings, paragraphs, list items and tables,
    without scripts, styles or navigation."""

    SKIP = {"script", "style", "noscript", "template", "svg", "nav", "head", "button", "select"}
    BLOCKS = {"p", "div", "section", "article", "br", "li", "tr", "blockquote", "pre", "dd", "dt",
              "figcaption", "caption", "aside", "header", "footer", "main", "table", "ul", "ol"}

    def __init__(self):
        from html.parser import HTMLParser

        outer = self

        class Parser(HTMLParser):
            def handle_starttag(self, tag, attrs):
                outer.start(tag, dict(attrs))

            def handle_startendtag(self, tag, attrs):
                outer.start(tag, dict(attrs))
                outer.end(tag)

            def handle_endtag(self, tag):
                outer.end(tag)

            def handle_data(self, data):
                outer.data(data)

        self.parser = Parser(convert_charrefs=True)
        self.lines, self.line, self.skip = [], [], 0
        self.rows, self.row, self.cell = None, None, None

    def feed(self, text):
        self.parser.feed(text)
        self.parser.close()
        self.flush()
        return "\n".join(self.lines)

    def flush(self, prefix=""):
        text = " ".join("".join(self.line).split())
        if text:
            self.lines.append(prefix + text)
        self.line = []

    def start(self, tag, attrs):
        if tag in self.SKIP:
            self.skip += 1
            return
        if self.skip:
            return
        if tag == "table":
            self.flush()
            self.rows = []
        elif tag == "tr" and self.rows is not None:
            self.row = []
        elif tag in ("td", "th") and self.row is not None:
            self.cell = []
        elif tag == "img" and attrs.get("alt", "").strip():
            self.line.append(f" [image: {' '.join(attrs['alt'].split())}] ")
        elif tag in self.BLOCKS or (len(tag) == 2 and tag[0] == "h" and tag[1].isdigit()):
            self.flush()

    def end(self, tag):
        if tag in self.SKIP:
            self.skip = max(0, self.skip - 1)
            return
        if self.skip:
            return
        if tag in ("td", "th") and self.cell is not None and self.row is not None:
            self.row.append("".join(self.cell))
            self.cell = None
        elif tag == "tr" and self.row is not None and self.rows is not None:
            self.rows.append(self.row)
            self.row = None
        elif tag == "table" and self.rows is not None:
            table = markdown_table(self.rows)
            if table:
                self.lines.append(table)
            self.rows = None
        elif len(tag) == 2 and tag[0] == "h" and tag[1].isdigit():
            self.flush("#" * min(int(tag[1]), 6) + " ")
        elif tag == "li":
            self.flush("- ")
        elif tag in self.BLOCKS:
            self.flush()

    def data(self, data):
        if self.skip:
            return
        if self.cell is not None:
            self.cell.append(data)
        else:
            self.line.append(data)


def html(path):
    return Readable().feed(plain(path))


def epub(path):
    """An e-book's chapters in reading order, each as its own `[chapter N]`."""
    import posixpath
    import zipfile
    from xml.etree import ElementTree

    with zipfile.ZipFile(path) as z:
        container = ElementTree.fromstring(z.read("META-INF/container.xml"))
        opf_path = next(e.get("full-path") for e in container.iter() if e.tag.endswith("rootfile"))
        opf = ElementTree.fromstring(z.read(opf_path))
        base = posixpath.dirname(opf_path)
        items = {e.get("id"): e.get("href") for e in opf.iter() if e.tag.endswith("}item")}
        spine = [items[e.get("idref")] for e in opf.iter() if e.tag.endswith("itemref") and e.get("idref") in items]
        chapters, size = [], 0
        for href in spine:
            name = posixpath.normpath(posixpath.join(base, href.split("#")[0]))
            try:
                info = z.getinfo(name)
            except KeyError:
                continue
            if info.file_size > MAX_TEXT_BYTES:
                continue
            text = Readable().feed(decoded(z.read(name))).strip()
            if not text:
                continue
            chapters.append(f"[chapter {len(chapters) + 1}]\n{text}")
            size += len(text)
            if size > MAX_CHARS:
                break
    return "\n\n".join(chapters)


DRAW = "{urn:oasis:names:tc:opendocument:xmlns:drawing:1.0}"
PRESENTATION = "{urn:oasis:names:tc:opendocument:xmlns:presentation:1.0}"


def odf_root(path):
    import zipfile
    from xml.etree import ElementTree

    with zipfile.ZipFile(path) as z:
        if z.getinfo("content.xml").file_size > MAX_ODS_XML:
            sys.exit("the document is too large to read")
        return ElementTree.fromstring(z.read("content.xml"))


def odf_text(el):
    """An OpenDocument paragraph's text, spaces and tabs included."""
    parts = [el.text or ""]
    for child in el:
        if child.tag == f"{TEXT}s":
            parts.append(" " * int(child.get(f"{TEXT}c", 1)))
        elif child.tag in (f"{TEXT}tab", f"{TEXT}line-break"):
            parts.append(" ")
        elif child.tag != f"{TEXT}note":
            parts.append(odf_text(child))
        parts.append(child.tail or "")
    return " ".join("".join(parts).split())


def odf_blocks(el, lines):
    for child in el:
        if child.tag == f"{TEXT}h":
            level = int(child.get(f"{TEXT}outline-level", 1))
            text = odf_text(child)
            if text:
                lines.append("#" * min(level, 6) + " " + text)
        elif child.tag == f"{TEXT}p":
            text = odf_text(child)
            if text:
                lines.append(text)
            odf_blocks(child, lines)
        elif child.tag == f"{TEXT}list":
            for item in child.iter(f"{TEXT}list-item"):
                text = " ".join(odf_text(p) for p in item.findall(f"{TEXT}p"))
                if text:
                    lines.append(f"- {text}")
        elif child.tag == f"{TABLE}table":
            rows = [
                [" ".join(odf_text(p) for p in c.iter(f"{TEXT}p")) for c in row.iter(f"{TABLE}table-cell")]
                for row in child.iter(f"{TABLE}table-row")
            ]
            table = markdown_table(rows)
            if table:
                lines.append(table)
        elif child.tag in (f"{TEXT}section", f"{OFFICE}text", f"{DRAW}frame", f"{DRAW}text-box"):
            odf_blocks(child, lines)


def odt(path):
    lines = []
    for body in odf_root(path).iter(f"{OFFICE}text"):
        odf_blocks(body, lines)
    return "\n".join(lines)


def odp(path, ocr=False):
    root = odf_root(path)
    pages = list(root.iter(f"{DRAW}page"))
    if ocr:
        sys.stdout.write(f"[file pages={len(pages)}]\n")
    slides = []
    for number, page in enumerate(pages, start=1):
        lines = []
        for frame in page.iter(f"{DRAW}frame"):
            if frame.get(f"{PRESENTATION}class") == "title":
                text = " ".join(odf_text(p) for p in frame.iter(f"{TEXT}p"))
                if text:
                    lines.append(f"## {text}")
                continue
            odf_blocks(frame, lines)
        notes = [odf_text(p) for n in page.iter(f"{PRESENTATION}notes") for p in n.iter(f"{TEXT}p")]
        notes = " ".join(n for n in notes if n)
        if notes:
            lines.append(f"Notes: {notes}")
        text = "\n".join(lines)
        if ocr:
            emit("slide", number, "text" if text else "empty", text)
        else:
            slides.append(f"[slide {number}]" + (f"\n{text}" if text else ""))
    return "" if ocr else "\n\n".join(slides)


RTF_SKIP = {"fonttbl", "colortbl", "stylesheet", "info", "pict", "header", "footer", "headerl",
            "headerr", "footerl", "footerr", "object", "themedata", "datastore", "xmlnstbl",
            "listtable", "listoverridetable", "rsidtbl", "generator", "latentstyles"}


def rtf(path):
    """Plain text out of RTF, with its code page, so Bulgarian survives."""
    with open(path, "rb") as f:
        raw = f.read(MAX_TEXT_BYTES).decode("latin-1")
    page = re.search(r"\\ansicpg(\d+)", raw)
    encoding = f"cp{page.group(1)}" if page else "cp1252"
    out, pending = [], bytearray()
    stack, skip, uc, drop = [], False, 1, 0

    def spill():
        if pending:
            out.append(pending.decode(encoding, errors="replace"))
            pending.clear()

    token = re.compile(r"\\([a-z]{1,32})(-?\d{1,10})? ?|\\'([0-9a-f]{2})|\\([^a-z])|([{}])|[\r\n]+|([^\\{}\r\n]+)", re.I)
    for m in token.finditer(raw):
        word, arg, hexed, symbol, brace, text = m.groups()
        if brace == "{":
            stack.append((skip, uc))
        elif brace == "}":
            spill()
            skip, uc = stack.pop() if stack else (False, 1)
        elif skip:
            continue
        elif symbol:
            spill()
            if symbol == "*":
                skip = True
            elif symbol in "~":
                out.append(" ")
            elif symbol in "\\{}":
                out.append(symbol)
        elif hexed:
            if drop:
                drop -= 1
            else:
                pending.append(int(hexed, 16))
        elif word:
            spill()
            if word in RTF_SKIP:
                skip = True
            elif word in ("par", "line", "row", "sect", "page"):
                out.append("\n")
            elif word in ("tab", "cell"):
                out.append(" ")
            elif word == "uc":
                uc = int(arg or 1)
            elif word == "u" and arg:
                out.append(chr(int(arg) % 65536))
                drop = uc
        elif text:
            spill()
            if drop:
                skipped = min(drop, len(text))
                text, drop = text[skipped:], drop - skipped
            out.append(text)
    spill()
    lines = [" ".join(line.split()) for line in "".join(out).split("\n")]
    return "\n".join(line for line in lines if line)


def legacy(path, kind, read, ocr):
    """A Word 97 or PowerPoint 97 file, converted by LibreOffice to its modern
    form and read as that."""
    import os
    import shutil
    import tempfile

    soffice = shutil.which("soffice") or shutil.which("libreoffice")
    if not soffice:
        sys.exit("old Word and PowerPoint files need LibreOffice on the server")
    with tempfile.TemporaryDirectory(prefix="dancho-read-") as work:
        # Its import filter goes by extension, and two conversions sharing a
        # profile wait on each other's lock.
        source = os.path.join(work, f"in.{kind[:-1]}")
        shutil.copyfile(path, source)
        command = [
            soffice,
            "-env:UserInstallation=file://" + os.path.join(work, "profile"),
            "--headless",
            "--convert-to",
            kind,
            "--outdir",
            work,
            source,
        ]
        try:
            done = subprocess.run(command, capture_output=True, text=True, timeout=OFFICE_SECONDS, check=False)
        except subprocess.TimeoutExpired:
            sys.exit("LibreOffice took too long to open the file")
        made = os.path.join(work, f"in.{kind}")
        if not os.path.exists(made):
            said = (done.stderr or done.stdout).strip().splitlines()
            sys.exit(f"LibreOffice could not open the file: {said[-1] if said else f'exit {done.returncode}'}")
        return read(made, ocr=ocr)


def main():
    path, media_type = sys.argv[1], sys.argv[2]
    # `ocr` is the project ingest. A file sent in a chat is read without it,
    # so a scan there still comes back empty instead of blocking the reply.
    ocr = len(sys.argv) > 3 and sys.argv[3] == "ocr"
    if len(sys.argv) > 4 and sys.argv[3] == "topdf":
        to_pdf(path, sys.argv[4])
        return
    if len(sys.argv) > 5 and sys.argv[3] == "render":
        pages = [int(n) for n in sys.argv[5].split(",") if n.strip().isdigit()]
        render(path, media_type, sys.argv[4], pages)
        return
    if media_type in IMAGES and ocr:
        text = image(path)
    elif media_type == PDF:
        text = pdf(path, ocr=ocr)
    elif media_type == DOCX:
        text = docx(path, ocr=ocr, pictures=ocr)
    elif media_type == PPTX:
        text = pptx(path, ocr=ocr)
    elif media_type == XLSX:
        text = xlsx(path)
    elif media_type == CSV:
        text = csv_text(path)
    elif media_type == XLS:
        text = xls(path)
    elif media_type == ODS:
        text = ods(path)
    elif media_type in (TXT, MD):
        text = plain(path)
    elif media_type == HTML:
        text = html(path)
    elif media_type == EPUB:
        text = epub(path)
    elif media_type == ODT:
        text = odt(path)
    elif media_type == ODP:
        text = odp(path, ocr=ocr)
    elif media_type == RTF:
        text = rtf(path)
    elif media_type == DOC:
        text = legacy(path, "docx", docx, ocr)
    elif media_type == PPT:
        text = legacy(path, "pptx", pptx, ocr)
    else:
        sys.exit(f"cannot read {media_type}")
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
