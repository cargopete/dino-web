#!/usr/bin/env python3
"""Slide layout for deploy/docgen.py: a title that wraps moves the accent bar
and the body below it rather than running into them."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

from docx import Document
from pptx import Presentation

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
import docgen  # noqa: E402

ONE_LINE = "Inflation"
# The deck that showed it: two lines at 44 pt, with the bar drawn through the second.
TWO_LINES = "Финансова геоикономика и монетарен плурализъм"
LONG_SLIDE = "Механизми за трансмисия на паричната политика при плаващ валутен курс и свободни капиталови потоци"


def build(spec):
    with tempfile.TemporaryDirectory() as work:
        out = Path(work) / "deck.pptx"
        subprocess.run(
            [sys.executable, str(ROOT / "docgen.py"), str(out)],
            input=json.dumps({"kind": "pptx", **spec}),
            text=True,
            check=True,
        )
        return Presentation(str(out))


def shapes(slide):
    named = {shape.name: shape for shape in slide.shapes}
    return named["title"], named["accent"], [s for s in slide.shapes if s.name == "text"]


def check(slide, lines):
    title, bar, rest = shapes(slide)
    size = title.text_frame.paragraphs[0].runs[0].font.size.pt
    estimated = docgen.wrapped(title.text_frame.text, size, title.width.inches - 2 * docgen.INSET_X)
    assert estimated == lines, (title.text_frame.text, estimated)
    bottom = title.top + title.height
    assert title.height.inches >= lines * size * docgen.LEADING / 72, title.height.inches
    assert bar.top >= bottom, (bar.top, bottom)
    for shape in rest:
        assert shape.top > bar.top + bar.height, (shape.name, shape.top, bar.top)
    return size


def main():
    for title in (ONE_LINE, TWO_LINES):
        deck = build(
            {
                "title": title,
                "subtitle": "Мария Иванова\nФак. № 12345",
                "slides": [{"title": ONE_LINE, "bullets": ["a"]}, {"title": LONG_SLIDE, "bullets": ["b"]}],
            }
        )
        first, short, long = deck.slides
        assert check(first, 1 if title == ONE_LINE else 2) == 44
        assert check(short, 1) == 32
        check(long, 2)
        subtitle = shapes(first)[2][0].text_frame
        assert [p.text for p in subtitle.paragraphs] == ["Мария Иванова", "Фак. № 12345"]
    # Past two lines at the largest size, the font comes down before the title goes to three.
    size, _ = docgen.fit_title(TWO_LINES * 2, (44, 40, 36, 32), 11.733)
    assert size < 44, size
    check_heading_font()
    check_page_numbers()
    check_manifest()
    print("ok")


def check_heading_font():
    """A theme font outranks a named one, so every style must name Arial and no theme."""
    with tempfile.TemporaryDirectory() as work:
        out = Path(work) / "doc.docx"
        spec = {"kind": "docx", "title": "Резитба", "blocks": [{"type": "heading", "text": "Кога"}]}
        subprocess.run([sys.executable, str(ROOT / "docgen.py"), str(out)], input=json.dumps(spec), text=True, check=True)
        styles = Document(str(out)).styles
        for name in ("Title", "Heading 1", "Normal"):
            fonts = styles[name].element.rPr.rFonts
            assert fonts.get(f"{{{fonts.nsmap['w']}}}ascii") == "Arial", name
            assert not any(key.endswith("Theme") or key.endswith("theme") for key in fonts.attrib), (name, fonts.attrib)


def check_page_numbers():
    """Replies on 1.0.61 said «…и автоматични номера на страниците» of files with no footer
    and no PAGE field (#443), so every Word file numbers its pages, appended to or not."""
    w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    with tempfile.TemporaryDirectory() as work:
        first, longer, older = (Path(work) / name for name in ("first.docx", "longer.docx", "older.docx"))
        recipe = {"kind": "docx", "title": "Рецепта", "blocks": [{"type": "paragraph", "text": "Лимони."}]}
        added = {"kind": "docx", "blocks": [{"type": "heading", "text": "Съвети"}]}
        Document().save(str(older))  # as made before files were numbered
        for spec, out in ((recipe, first), ({**added, "base": str(first)}, longer), ({**added, "base": str(older)}, older)):
            subprocess.run([sys.executable, str(ROOT / "docgen.py"), str(out)], input=json.dumps(spec), text=True, check=True)
            footer = Document(str(out)).sections[-1].footer
            assert not footer.is_linked_to_previous, f"{out.name}: no footer part"
            fields = [t.text.strip() for t in footer._element.iter(f"{{{w}}}instrText")]
            assert fields == ["PAGE"], (out.name, fields)
            # A cached number would be read back as a footer that says "1".
            assert not any(p.text.strip() for p in footer.paragraphs), out.name


def check_manifest():
    """The manifest read back from a file says what it holds (#443: a reply claimed a
    numbered contents and charts the file did not have)."""
    import zipfile

    with tempfile.TemporaryDirectory() as work:
        out = Path(work) / "doc.docx"
        spec = {"kind": "docx", "title": "Доклад", "blocks": [
            {"type": "paragraph", "text": "Текст."},
            {"type": "table", "rows": [["a", "b"], ["1", "2"]]},
        ]}
        done = subprocess.run([sys.executable, str(ROOT / "docgen.py"), str(out)], input=json.dumps(spec),
                              text=True, check=True, capture_output=True)
        said = json.loads(done.stdout.strip().splitlines()[-1])
        assert said == {"kind": "docx", "page_numbers": True, "contents": False, "charts": 0,
                        "pictures": 0, "tables": 1}, said
        # A file with a TOC field and a chart part reports them; one without a footer, no numbers.
        plain = Path(work) / "plain.docx"
        doc = Document()
        doc.add_paragraph("x")
        doc.save(str(plain))
        assert docgen.manifest(str(plain), "docx")["page_numbers"] is False
        rich = Path(work) / "rich.docx"
        with zipfile.ZipFile(plain) as src, zipfile.ZipFile(rich, "w") as dst:
            for item in src.infolist():
                data = src.read(item.filename)
                if item.filename == "word/document.xml":
                    data = data.replace(b"<w:body>", b'<w:body><w:p><w:r><w:instrText> TOC \\o "1-3" </w:instrText></w:r></w:p>')
                dst.writestr(item.filename, data)
            dst.writestr("word/charts/chart1.xml", "<c/>")
        found = docgen.manifest(str(rich), "docx")
        assert found["contents"] is True and found["charts"] == 1, found


if __name__ == "__main__":
    main()
