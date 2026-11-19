#!/usr/bin/env python3
"""A report is a real PDF and a real Word file: a title page, a contents list
with page numbers, equations, and references that name a page or a section."""

import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
import report  # noqa: E402

SENTENCE = "Both processes move electrons along a membrane and depend on enzymes named in the chapter. "
FRAMING = "The report is below. Tap the download button to get it as a PDF."


def body(repeats, cite=True):
    mark = " [cite: Bio notes.pdf, p. 12]" if cite else ""
    return (
        f"## Photosynthesis\n\nPlants store energy as sugar{mark}. "
        "The change is $6CO_2 + 6H_2O \\rightarrow C_6H_{12}O_6 + 6O_2$.\n\n"
        "$$E = mc^2$$\n\n"
        "Light reactions capture photons [cite: Lecture 3.pptx, section 2.1].\n\n"
        "## Respiration\n\nCells release that energy. A fraction $\\frac{a}{b}$ is lost as heat "
        "[cite: Bio notes.pdf, p. 14].\n\n"
        + SENTENCE * repeats
    )


def spec(markdown, **extra):
    base = {
        "title": "Energy in the cell",
        "subject": "Biology",
        "date": "19 November 2026",
        "format": "pdf",
        "lang": "en",
        "markdown": f"{FRAMING}\n\n# Energy in the cell\nStudent: ____\nDate: today\n\n{markdown}",
        "check_length": False,
    }
    base.update(extra)
    return base


def pdf_of(markdown, **extra):
    info = report.build(spec(markdown, **extra), "/tmp/dancho-report-test.pdf")
    return info


def main():
    if report.typst_bin() is None:
        sys.exit("typst is not installed; run deploy/install-typst.py")

    info = pdf_of(body(50), pages=2, check_length=True)
    assert info["body_pages"] == 2, info["body_pages"]
    whole = "\n".join(info["text"])
    assert FRAMING not in whole
    assert "download button" not in whole.lower()
    assert "Energy in the cell" in info["text"][0]
    assert "Student:" in info["text"][0]
    assert "19 November 2026" in info["text"][0]
    assert "Photosynthesis" not in info["text"][0], "the title page is its own page"
    contents = info["text"][1]
    assert "Contents" in contents
    assert "Photosynthesis" in contents
    # A dot leader and a page number, not a contents list of bare names.
    assert ". ." in contents
    line = next(line for line in contents.splitlines() if "Photosynthesis" in line)
    assert any(char.isdigit() for char in line), line
    assert "Photosynthesis" in info["text"][2]
    assert "Bio notes.pdf, p. 12" in whole
    assert "Lecture 3.pptx, section 2.1" in whole
    assert "Bio notes.pdf, p. 14" in whole
    assert r"\rightarrow" not in whole and r"\frac" not in whole
    assert "6C" in whole or "CO" in whole

    try:
        pdf_of(body(80), pages=2, check_length=True)
    except report.ReportError as error:
        assert "10%" in str(error) and "Shorten" in str(error), error
    else:
        raise AssertionError("three pages were accepted as two")

    try:
        pdf_of("## Only\n\nA claim [cite: notes.pdf].\n", check_length=False)
    except report.ReportError as error:
        assert "no page or section" in str(error), error
    else:
        raise AssertionError("a bare file name was accepted as a reference")

    try:
        pdf_of("## Topic\n\nText.\n\n## References\n\n- notes.pdf\n", check_length=False)
    except report.ReportError as error:
        assert "notes.pdf" in str(error) and "page or section" in str(error), error
    else:
        raise AssertionError("a references list of file names was accepted")

    # Converting the same report does not apply the length check again.
    converted = pdf_of(body(20), pages=2, check_length=False, format="docx")
    assert converted["body_pages"] == 1
    report.build(spec(body(20), format="docx", check_length=False), "/tmp/dancho-report-test.docx")
    xml = zipfile.ZipFile("/tmp/dancho-report-test.docx").read("word/document.xml").decode("utf-8")
    assert xml.count('w:type="page"') >= 2, "a page break after the title and after the contents"
    assert 'TOC \\o "1-3"' in xml
    assert "Energy in the cell" in xml
    assert FRAMING not in xml
    assert "download button" not in xml.lower()
    assert "Bio notes.pdf, p. 12" in xml
    assert "Lecture 3.pptx, section 2.1" in xml
    assert "m:oMath" in xml and "m:sSub" in xml
    assert r"\rightarrow" not in xml

    bulgarian = pdf_of(body(5), lang="bg", check_length=False)
    assert "Ученик" in bulgarian["text"][0]
    assert "Съдържание" in bulgarian["text"][1]
    assert "Източници" in "\n".join(bulgarian["text"])
    print("ok")


if __name__ == "__main__":
    main()
