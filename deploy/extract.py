#!/usr/bin/env python3
"""Prints the text of a PDF, Word or PowerPoint file, for dancho to read.

argv[1] is the file, argv[2] its media type. Text goes to stdout; nothing is
written anywhere else.
"""

import sys

PDF = "application/pdf"
DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
PPTX = "application/vnd.openxmlformats-officedocument.presentationml.presentation"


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


def main():
    path, media_type = sys.argv[1], sys.argv[2]
    if media_type == PDF:
        text = pdf(path)
    elif media_type == DOCX:
        text = docx(path)
    elif media_type == PPTX:
        text = pptx(path)
    else:
        sys.exit(f"cannot read {media_type}")
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
