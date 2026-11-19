#!/usr/bin/env python3
"""A student report as a real PDF or Word file.

The model sends the body as Markdown. This adds the title page, the page
break, the table of contents and the references, and leaves out anything that
was only meant for the chat. The PDF is laid out by typst, so the contents
list real page numbers and equations are drawn. The Word file carries a TOC
field, with those page numbers filled in until Word updates it.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

# A full body page of this template: DejaVu Serif 11pt, A4, the margins below.
# chat.rs quotes the same figure in make_report's description.
WORDS_PER_PAGE = 300

FONT = "DejaVu Serif"
PAGE = "a4"
# How far a laid-out body may stray from the length that was asked for.
TOLERANCE = 0.10

LABELS = {
    "en": {
        "student": "Student",
        "date": "Date",
        "contents": "Contents",
        "references": "References",
    },
    "bg": {
        "student": "Ученик",
        "date": "Дата",
        "contents": "Съдържание",
        "references": "Източници",
    },
}

# A line the model wrote to the person, not to the page.
FRAMING = re.compile(
    r"(the report is below|tap the download|download button|here is the report|"
    r"here'?s the report|the (pdf|word document|file) is (below|ready)|"
    r"докладът е по-долу|ето доклад|бутона за сваляне|натисни.*сваля)",
    re.I,
)
META_LINE = re.compile(
    r"^(student|ученик|date|дата|table of contents|contents|съдържание)\b",
    re.I,
)
REFERENCES = {
    "references",
    "bibliography",
    "sources",
    "източници",
    "литература",
    "използвана литература",
    "цитирана литература",
}
CITE = re.compile(r"\[cite\s*:\s*([^\]]+)\]", re.I)
PLACE = re.compile(
    r"^(?P<file>.+?)\s*,\s*(?P<kind>pp?\.|pages?|sections?|slides?|§|стр\.?|с\.|раздел|слайд)\s*(?P<loc>.+)$",
    re.I,
)
INLINE = re.compile(r"(\*\*[^*]+\*\*|\*[^*]+\*|`[^`]+`)")

# LaTeX commands typst and Word both know how to draw.
SYMBOLS = {
    "rightarrow": ("arrow.r", "→"),
    "to": ("arrow.r", "→"),
    "leftarrow": ("arrow.l", "←"),
    "times": ("times", "×"),
    "cdot": ("dot.c", "·"),
    "pm": ("plus.minus", "±"),
    "mp": ("minus.plus", "∓"),
    "leq": ("lt.eq", "≤"),
    "geq": ("gt.eq", "≥"),
    "neq": ("eq.not", "≠"),
    "approx": ("approx", "≈"),
    "equiv": ("equiv", "≡"),
    "infty": ("infinity", "∞"),
    "partial": ("partial", "∂"),
    "sum": ("sum", "∑"),
    "int": ("integral", "∫"),
    "ldots": ("dots", "…"),
    "cdots": ("dots.c", "⋯"),
    "circ": ("circle.stroked.small", "∘"),
    "degree": ("degree", "°"),
    "alpha": ("alpha", "α"),
    "beta": ("beta", "β"),
    "gamma": ("gamma", "γ"),
    "delta": ("delta", "δ"),
    "Delta": ("Delta", "Δ"),
    "theta": ("theta", "θ"),
    "lambda": ("lambda", "λ"),
    "mu": ("mu", "μ"),
    "pi": ("pi", "π"),
    "sigma": ("sigma", "σ"),
    "omega": ("omega", "ω"),
    "Omega": ("Omega", "Ω"),
}


class ReportError(Exception):
    """A report the model can fix by calling the tool again."""


def labels(lang):
    return LABELS.get(lang, LABELS["en"])


def typst_bin():
    found = shutil.which("typst")
    if found:
        return found
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.dirname(here)
    for path in (
        os.path.join(os.path.dirname(sys.executable), "typst"),
        os.path.join(root, ".venv", "bin", "typst"),
        os.path.expanduser("~/.local/bin/typst"),
    ):
        if os.path.isfile(path) and os.access(path, os.X_OK):
            return path
    return None


def words_of(markdown):
    text = CITE.sub(" ", markdown)
    text = re.sub(r"[#$*_`>|\\\[\](){}]", " ", text)
    return len(text.split())


def strip_preamble(markdown, title):
    """Drops a chat sentence, a repeated title, and a hand-written contents
    list from the top. The title page and contents are added here."""
    lines = markdown.replace("\r\n", "\n").split("\n")
    index = 0
    title_key = title.strip().lower()
    while index < len(lines):
        raw = lines[index].strip()
        if not raw:
            index += 1
            continue
        text = raw.lstrip("#").strip()
        if text.lower() == title_key or META_LINE.match(text):
            index += 1
            continue
        if not raw.startswith("#") and FRAMING.search(raw) and len(raw) < 280:
            index += 1
            continue
        break
    return "\n".join(lines[index:]).strip()


def heading_text(line):
    text = line.strip().lstrip("#").strip()
    return re.sub(r"^\d+(?:\.\d+)*\.?\s+", "", text).strip()


def is_references(text):
    return heading_text(text).lower().rstrip(":") in REFERENCES


def parse_place(part):
    part = part.strip()
    if not part:
        return None
    found = PLACE.match(part)
    if not found:
        return {"file": part, "page": None, "section": None, "slide": False}
    kind = found.group("kind").lower()
    loc = found.group("loc").strip().strip(".")
    file = found.group("file").strip()
    if kind.startswith("sec") or kind in ("§", "раздел"):
        return {"file": file, "page": None, "section": loc, "slide": False}
    if kind.startswith("sl") or kind == "слайд":
        return {"file": file, "page": loc, "section": None, "slide": True}
    return {"file": file, "page": loc, "section": None, "slide": False}


def place_label(ref):
    if ref["section"]:
        return f"{ref['file']}, section {ref['section']}"
    if ref["slide"]:
        return f"{ref['file']}, slide {ref['page']}"
    if ref["page"]:
        return f"{ref['file']}, p. {ref['page']}"
    return ref["file"]


def take_cites(text, refs):
    """Replaces `[cite: file, p. 12]` with a number, collecting the sources."""

    def replace(mark):
        numbers = []
        for part in mark.group(1).split(";"):
            ref = parse_place(part)
            if ref is None:
                continue
            if not ref["page"] and not ref["section"]:
                raise ReportError(
                    f"The citation of {ref['file']} has no page or section. Cite it as "
                    f"[cite: {ref['file']}, p. 12] or [cite: {ref['file']}, section 3.2], "
                    "and call make_report again."
                )
            numbers.append(str(add_ref(refs, ref)))
        return "".join(f"\x00cite{n}\x00" for n in numbers)

    return CITE.sub(replace, text)


def inline_parts(text):
    """Bold, italic and code, around citation marks, as (kind, text)."""
    parts = []
    for piece in re.split(r"(\x00cite\d+\x00)", text):
        if not piece:
            continue
        cite = re.fullmatch(r"\x00cite(\d+)\x00", piece)
        if cite:
            parts.append(("cite", cite.group(1)))
            continue
        for chunk in INLINE.split(piece):
            if not chunk:
                continue
            if chunk.startswith("**") and chunk.endswith("**") and len(chunk) > 4:
                parts.append(("bold", chunk[2:-2]))
            elif chunk.startswith("*") and chunk.endswith("*") and len(chunk) > 2:
                parts.append(("italic", chunk[1:-1]))
            elif chunk.startswith("`") and chunk.endswith("`"):
                parts.append(("code", chunk[1:-1]))
            else:
                parts.append(("text", chunk))
    return parts


def split_math(text):
    """Text with `$...$` and citation marks, as (kind, value) pieces."""
    pieces = []
    index = 0
    while index < len(text):
        start = text.find("$", index)
        if start < 0:
            pieces.extend(inline_parts(text[index:]))
            break
        if start > index:
            pieces.extend(inline_parts(text[index:start]))
        if text.startswith("$$", start):
            end = text.find("$$", start + 2)
            if end < 0:
                pieces.extend(inline_parts(text[start:]))
                break
            pieces.append(("display", text[start + 2 : end].strip()))
            index = end + 2
            continue
        end = text.find("$", start + 1)
        if end < 0:
            pieces.extend(inline_parts(text[start:]))
            break
        pieces.append(("math", text[start + 1 : end].strip()))
        index = end + 1
    return pieces


def parse_blocks(markdown, refs):
    lines = markdown.split("\n")
    blocks = []
    index = 0

    def paragraph(text):
        text = take_cites(text.strip(), refs)
        if text:
            blocks.append(("paragraph", split_math(text)))

    while index < len(lines):
        line = lines[index]
        stripped = line.strip()
        if not stripped:
            index += 1
            continue
        if stripped.startswith("$$"):
            # $$E = mc^2$$ on one line, or $$ / equation / $$ across lines.
            if stripped.endswith("$$") and len(stripped) > 3:
                tex = stripped.strip("$").strip()
                if tex:
                    blocks.append(("display", tex))
                index += 1
                continue
            body = []
            index += 1
            while index < len(lines) and lines[index].strip() != "$$":
                body.append(lines[index])
                index += 1
            index += 1
            tex = " ".join(body).strip().strip("$").strip()
            if tex:
                blocks.append(("display", tex))
            continue
        if stripped.startswith("#"):
            level = len(stripped) - len(stripped.lstrip("#"))
            blocks.append(("heading", max(1, min(3, level)), heading_text(stripped)))
            index += 1
            continue
        if stripped.startswith(("```", "~~~")):
            fence = stripped[:3]
            code = []
            index += 1
            while index < len(lines) and not lines[index].strip().startswith(fence):
                code.append(lines[index])
                index += 1
            index += 1
            blocks.append(("code", "\n".join(code)))
            continue
        if re.match(r"^[-*]\s+", stripped) or re.match(r"^\d+[.)]\s+", stripped):
            ordered = bool(re.match(r"^\d+[.)]\s+", stripped))
            items = []
            while index < len(lines):
                item = lines[index].strip()
                bullet = re.match(r"^([-*]|\d+[.)])\s+(.*)$", item)
                if not bullet:
                    break
                items.append(split_math(take_cites(bullet.group(2), refs)))
                index += 1
            blocks.append(("list", ordered, items))
            continue
        if stripped.startswith(">"):
            quoted = []
            while index < len(lines) and lines[index].strip().startswith(">"):
                quoted.append(lines[index].strip().lstrip(">").strip())
                index += 1
            paragraph(" ".join(quoted))
            continue
        if "|" in stripped and index + 1 < len(lines) and re.match(r"^\s*\|?\s*:?-{3,}", lines[index + 1]):
            rows = []
            while index < len(lines) and "|" in lines[index]:
                cells = [cell.strip() for cell in lines[index].strip().strip("|").split("|")]
                if not re.fullmatch(r"[:\-\s|]+", lines[index].strip()):
                    rows.append(cells)
                index += 1
            if rows:
                blocks.append(("table", [[split_math(take_cites(c, refs)) for c in row] for row in rows]))
            continue
        collected = [stripped]
        index += 1
        while index < len(lines) and lines[index].strip() and not lines[index].strip().startswith(("#", "```", "~~~", ">", "|", "- ", "* ")) and not re.match(r"^\d+[.)]\s+", lines[index].strip()):
            collected.append(lines[index].strip())
            index += 1
        paragraph(" ".join(collected))
    return blocks


def add_ref(refs, ref):
    key = (ref["file"], ref["page"], ref["section"], ref["slide"])
    if key not in refs["index"]:
        refs["index"][key] = len(refs["list"]) + 1
        refs["list"].append(ref)
    return refs["index"][key]


def drop_written_references(blocks):
    """A references section the model wrote by hand is rebuilt from the citations."""
    for index, block in enumerate(blocks):
        if block[0] == "heading" and is_references(block[2]):
            return blocks[:index]
    return blocks


def harvest_reference_lines(markdown, refs):
    """Sources listed as `file.pdf, p. 12` with no `[cite:]` still count."""
    in_refs = False
    for line in markdown.splitlines():
        stripped = line.strip()
        if stripped.startswith("#") and is_references(stripped):
            in_refs = True
            continue
        if in_refs and stripped.startswith("#"):
            break
        if not in_refs or CITE.search(stripped):
            continue
        text = re.sub(r"^(?:[-*]|\d+[.)])\s*", "", stripped).strip()
        ref = parse_place(text) if text else None
        if ref and (ref["page"] or ref["section"]):
            add_ref(refs, ref)


def bare_reference(text):
    """A references line that names a file and nothing else."""
    text = re.sub(r"^\s*(?:[-*]|\d+[.)])\s*", "", text).strip()
    if not text or CITE.search(text) or PLACE.match(text):
        return None
    if re.search(r"\b(p{1,2}\.|page|section|slide|§|стр|раздел|слайд)\b", text, re.I):
        return None
    if re.search(r"\.\w{2,4}$", text) or len(text.split()) <= 6:
        return text
    return None


def check_hand_references(markdown):
    """The model sometimes lists only file names. Those are not references."""
    in_refs = False
    for line in markdown.splitlines():
        stripped = line.strip()
        if stripped.startswith("#") and is_references(stripped):
            in_refs = True
            continue
        if in_refs and stripped.startswith("#"):
            in_refs = False
        if not in_refs:
            continue
        bare = bare_reference(stripped)
        if bare:
            raise ReportError(
                f"The reference {bare!r} names the file and not the page or section. "
                "Cite the claim as [cite: file name, p. 12] or [cite: file name, section 3.2] "
                "and call make_report again."
            )


# --- maths -----------------------------------------------------------------


def read_command(tex, index):
    index += 1
    if index >= len(tex):
        return "", index
    if not tex[index].isalpha():
        return tex[index], index + 1
    end = index
    while end < len(tex) and tex[end].isalpha():
        end += 1
    return tex[index:end], end


def parse_atom(tex, index):
    """One math atom, and the index after it. A brace group is its contents."""
    while index < len(tex) and tex[index].isspace():
        index += 1
    if index >= len(tex) or tex[index] in "}]_^":
        return [], index
    if tex[index] == "{":
        inner, index = parse_seq(tex, index + 1)
        if index < len(tex) and tex[index] == "}":
            index += 1
        return inner, index
    if tex[index] != "\\":
        return [("text", tex[index])], index + 1
    command, index = read_command(tex, index)
    if command == "frac":
        numerator, index = parse_atom(tex, index)
        denominator, index = parse_atom(tex, index)
        return [("frac", numerator, denominator)], index
    if command == "sqrt":
        degree = None
        if index < len(tex) and tex[index] == "[":
            degree, index = parse_seq(tex, index + 1)
            if index < len(tex) and tex[index] == "]":
                index += 1
        body, index = parse_atom(tex, index)
        return [("sqrt", degree, body)], index
    if command in ("text", "mathrm", "textrm", "operatorname"):
        inner, index = parse_atom(tex, index)
        return [("text", flatten_text(inner))], index
    if command in ("left", "right"):
        return [], index
    if command in SYMBOLS or command in (",", ";", "!", ":"):
        return [("sym", command)], index
    return [("text", command if len(command) != 1 else command)], index


def parse_seq(tex, index):
    """Atoms up to a closing brace or bracket. `_` and `^` bind to the atom before them."""
    nodes = []
    while index < len(tex):
        while index < len(tex) and tex[index].isspace():
            index += 1
        if index >= len(tex) or tex[index] in "}]":
            break
        if tex[index] in "_^":
            kind = "sub" if tex[index] == "_" else "sup"
            atom, index = parse_atom(tex, index + 1)
            if nodes and nodes[-1][0] in ("sub", "sup") and nodes[-1][0] != kind:
                previous = nodes.pop()
                sub = previous[2] if previous[0] == "sub" else atom
                sup = atom if kind == "sup" else previous[2]
                nodes.append(("subsup", previous[1], sub, sup))
                continue
            if nodes and nodes[-1][0] == "text" and len(nodes[-1][1]) > 1:
                text = nodes[-1][1]
                nodes[-1] = ("text", text[:-1])
                base = [("text", text[-1])]
            elif nodes:
                base = [nodes.pop()]
            else:
                base = [("text", "")]
            nodes.append((kind, base, atom))
            continue
        extra, index = parse_atom(tex, index)
        if not extra and index < len(tex) and tex[index] not in "}]_^ \t\n":
            index += 1
        nodes.extend(extra)
    return nodes, index


def parse_math(tex):
    nodes, _ = parse_seq(tex, 0)
    return merge_text(nodes)


def merge_text(nodes):
    merged = []
    for node in nodes:
        if node[0] == "group":
            node = ("group", merge_text(node[1]))
        elif node[0] in ("sub", "sup"):
            node = (node[0], merge_text(node[1]), merge_text(node[2]))
        elif node[0] == "frac":
            node = ("frac", merge_text(node[1]), merge_text(node[2]))
        elif node[0] == "sqrt":
            node = ("sqrt", None if node[1] is None else merge_text(node[1]), merge_text(node[2]))
        if (
            node[0] == "text"
            and merged
            and merged[-1][0] == "text"
            and merged[-1][1][-1:].isalnum()
            and node[1][:1].isalnum()
        ):
            merged[-1] = ("text", merged[-1][1] + node[1])
        else:
            merged.append(node)
    return merged


def merge_scripts(nodes):
    """`H_2^2` is one base with a sub and a sup, as LaTeX reads it."""
    merged = []
    for node in nodes:
        if node[0] in ("sub", "sup") and merged and merged[-1][0] in ("sub", "sup") and merged[-1][1] == node[1]:
            sub = merged[-1][2] if merged[-1][0] == "sub" else node[2]
            sup = node[2] if node[0] == "sup" else merged[-1][2]
            if merged[-1][0] != node[0]:
                merged[-1] = ("subsup", node[1], sub, sup)
                continue
        merged.append(node)
    return merged


def flatten_text(nodes):
    out = []
    for node in nodes:
        if node[0] == "text":
            out.append(node[1])
        elif node[0] == "group":
            out.append(flatten_text(node[1]))
    return "".join(out)


def typst_text(text):
    # A single letter is a variable, set italic; a formula such as CO₂ stays upright.
    if len(text) == 1 and text.isalpha() or text.isdigit():
        return text
    return 'upright("' + text.replace("\\", "\\\\").replace('"', '\\"') + '")'


def typst_math(nodes):
    parts = []
    for node in nodes:
        kind = node[0]
        if kind == "text":
            parts.append(typst_text(node[1]))
        elif kind == "sym":
            symbol = SYMBOLS.get(node[1])
            parts.append(symbol[0] if symbol else "med")
        elif kind == "group":
            parts.append("(" + typst_math(node[1]) + ")")
        elif kind == "sub":
            parts.append(typst_math(node[1]) + "_" + typst_group(node[2]))
        elif kind == "sup":
            parts.append(typst_math(node[1]) + "^" + typst_group(node[2]))
        elif kind == "subsup":
            parts.append(typst_math(node[1]) + "_" + typst_group(node[2]) + "^" + typst_group(node[3]))
        elif kind == "frac":
            parts.append("frac(" + typst_math(node[1]) + ", " + typst_math(node[2]) + ")")
        elif kind == "sqrt":
            if node[1]:
                parts.append("root(" + typst_math(node[1]) + ", " + typst_math(node[2]) + ")")
            else:
                parts.append("sqrt(" + typst_math(node[2]) + ")")
    return " ".join(part for part in parts if part)


def typst_group(nodes):
    body = typst_math(nodes)
    if len(nodes) == 1 and nodes[0][0] in ("text", "sym"):
        return body
    return "(" + body + ")"


def xml_escape(text):
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def omml_run(text, upright):
    if not text:
        return ""
    style = "<m:rPr><m:sty m:val=\"p\"/></m:rPr>" if upright else ""
    return f"<m:r>{style}<m:t xml:space=\"preserve\">{xml_escape(text)}</m:t></m:r>"


def omml_nodes(nodes):
    parts = []
    for node in nodes:
        kind = node[0]
        if kind == "text":
            upright = not (len(node[1]) == 1 and node[1].isalpha())
            parts.append(omml_run(node[1], upright))
        elif kind == "sym":
            symbol = SYMBOLS.get(node[1])
            parts.append(omml_run(symbol[1] if symbol else " ", True))
        elif kind == "group":
            parts.append(omml_nodes(node[1]))
        elif kind == "sub":
            parts.append(f"<m:sSub><m:e>{omml_nodes(node[1])}</m:e><m:sub>{omml_nodes(node[2])}</m:sub></m:sSub>")
        elif kind == "sup":
            parts.append(f"<m:sSup><m:e>{omml_nodes(node[1])}</m:e><m:sup>{omml_nodes(node[2])}</m:sup></m:sSup>")
        elif kind == "subsup":
            parts.append(
                "<m:sSubSup><m:e>"
                + omml_nodes(node[1])
                + "</m:e><m:sub>"
                + omml_nodes(node[2])
                + "</m:sub><m:sup>"
                + omml_nodes(node[3])
                + "</m:sup></m:sSubSup>"
            )
        elif kind == "frac":
            parts.append(f"<m:f><m:num>{omml_nodes(node[1])}</m:num><m:den>{omml_nodes(node[2])}</m:den></m:f>")
        elif kind == "sqrt":
            degree = omml_nodes(node[1]) if node[1] else ""
            hide = "" if node[1] else "<m:radPr><m:degHide m:val=\"1\"/></m:radPr>"
            parts.append(f"<m:rad>{hide}<m:deg>{degree}</m:deg><m:e>{omml_nodes(node[2])}</m:e></m:rad>")
    return "".join(parts)


MATH_NS = "http://schemas.openxmlformats.org/officeDocument/2006/math"


def omml(tex, display):
    body = omml_nodes(parse_math(tex))
    if not body:
        return ""
    math = f'<m:oMath xmlns:m="{MATH_NS}">{body}</m:oMath>'
    if display:
        return f'<m:oMathPara xmlns:m="{MATH_NS}">{math}</m:oMathPara>'
    return math


# --- typst -----------------------------------------------------------------


def escape_typst(text):
    return "".join("\\" + char if char in "\\#$*_`@<>[]" else char for char in text)


def typst_inlines(pieces):
    out = []
    for kind, value in pieces:
        if kind == "text":
            out.append(escape_typst(value))
        elif kind == "bold":
            out.append("#strong[" + escape_typst(value) + "]")
        elif kind == "italic":
            out.append("#emph[" + escape_typst(value) + "]")
        elif kind == "code":
            out.append("#raw(\"" + value.replace("\\", "\\\\").replace('"', '\\"') + "\")")
        elif kind == "cite":
            out.append(f"#super[{value}]")
        elif kind in ("math", "display"):
            out.append("$ " + typst_math(parse_math(value)) + " $")
    return "".join(out)


def typst_body(blocks, refs, names):
    parts = []
    for block in blocks:
        if block[0] == "heading":
            parts.append("=" * block[1] + " " + escape_typst(block[2]))
        elif block[0] == "paragraph":
            parts.append(typst_inlines(block[1]))
        elif block[0] == "display":
            parts.append("$ " + typst_math(parse_math(block[1])) + " $")
        elif block[0] == "code":
            fence = "`" * max(3, max((len(run) for run in re.findall(r"`+", block[1])), default=2) + 1)
            parts.append(fence + "\n" + block[1] + "\n" + fence)
        elif block[0] == "list":
            marker = "+" if block[1] else "-"
            parts.append("\n".join(f"{marker} {typst_inlines(item)}" for item in block[2]))
        elif block[0] == "table":
            width = max(len(row) for row in block[1])
            cells = []
            for row in block[1]:
                for column in range(width):
                    cell = row[column] if column < len(row) else []
                    cells.append("[" + typst_inlines(cell) + "]")
            parts.append(f"#table(columns: {width}, inset: 6pt, align: left, {', '.join(cells)})")
    if refs["list"]:
        parts.append("= " + names["references"])
        for number, ref in enumerate(refs["list"], start=1):
            parts.append(f"{number}. {escape_typst(place_label(ref))}")
    return "\n\n".join(parts)


def typst_document(spec, blocks, refs):
    names = labels(spec.get("lang") or "en")
    title = escape_typst(str(spec.get("title") or "Report"))
    subject = str(spec.get("subject") or "").strip()
    student = str(spec.get("student") or "").strip()
    date = escape_typst(str(spec.get("date") or ""))
    subject_line = f"#v(12pt)\n    #text(size: 14pt)[{escape_typst(subject)}]" if subject else ""
    who = escape_typst(student) if student else "#box(width: 3.6cm, stroke: (bottom: 0.6pt))"
    lang = "bg" if spec.get("lang") == "bg" else "en"
    return f"""#set page(paper: "{PAGE}", margin: (top: 2.2cm, bottom: 2.2cm, x: 2.5cm), numbering: none)
#set text(font: "{FONT}", size: 11pt, lang: "{lang}")
#set par(justify: true, leading: 0.65em, spacing: 0.85em)
#set heading(numbering: "1.1")

#page(margin: 2.5cm)[
  #set par(justify: false)
  #v(1fr)
  #align(center)[
    #set text(hyphenate: false)
    #text(size: 22pt, weight: "bold")[{title}]
    {subject_line}
    #v(28pt)
    #text(size: 12pt)[
      {names["student"]}: {who} \\
      #v(8pt)
      {names["date"]}: {date}
    ]
  ]
  #v(2fr)
]

#set page(numbering: "1")
#counter(page).update(1)
#outline(title: [{names["contents"]}], depth: 3, indent: 1.2em)
#pagebreak()

{typst_body(blocks, refs, names)}
"""


def compile_pdf(source, dest):
    binary = typst_bin()
    if not binary:
        raise ReportError(
            "typst is not installed, so the PDF cannot be laid out. "
            "deploy/install-typst.py, which deploy/release.sh runs, installs it."
        )
    with tempfile.TemporaryDirectory(prefix="dancho-report-") as work:
        path = os.path.join(work, "report.typ")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(source)
        pdf = os.path.join(work, "report.pdf")
        done = subprocess.run(
            [binary, "compile", "--root", work, path, pdf],
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
        if done.returncode != 0 or not os.path.exists(pdf):
            said = [line.strip() for line in (done.stderr or done.stdout).splitlines() if line.strip()]
            detail = said[-1] if said else "typst produced no PDF"
            raise ReportError(f"the report could not be laid out: {detail}")
        shutil.copyfile(pdf, dest)


def layout_of(pdf_path):
    import fitz

    doc = fitz.open(pdf_path)
    toc = [(level, title, page) for level, title, page in doc.get_toc() if title.strip()]
    if not toc:
        raise ReportError("the report needs headings, written as lines starting with ##, so the contents can list them")
    first = min(page for _, _, page in toc)
    return {
        "pages": doc.page_count,
        "body_pages": doc.page_count - first + 1,
        "toc": toc,
        "text": [page.get_text() for page in doc],
    }


def length_error(kind, actual, wanted, body_words, fmt):
    low = wanted * (1 - TOLERANCE)
    high = wanted * (1 + TOLERANCE)
    if kind == "words":
        span = f"{low:.0f}–{high:.0f}"
        have = "word" if actual == 1 else "words"
        asked = "word" if wanted == 1 else "words"
    else:
        span = f"{low:.1f}–{high:.1f}"
        have = "page" if actual == 1 else "pages"
        asked = "page" if wanted == 1 else "pages"
    aim = int(round(wanted * WORDS_PER_PAGE)) if kind == "pages" else wanted
    direction = "Shorten" if actual > high else "Lengthen"
    near = f" About {aim} words of body fills {wanted:g} {asked}." if kind == "pages" else ""
    raise ReportError(
        f"The body is {actual} {have}; {wanted:g} {asked} was asked, and 10% allows {span}.{near} "
        f"This body is {body_words} words. {direction} it and call make_report again with format {fmt}. "
        "Do not add a title page, a table of contents, or a sentence about downloading."
    )


def check_length(spec, info, body_words):
    if not spec.get("check_length", True):
        return
    fmt = spec.get("format") or "pdf"
    pages = spec.get("pages")
    if isinstance(pages, (int, float)) and pages > 0:
        if not (pages * (1 - TOLERANCE) <= info["body_pages"] <= pages * (1 + TOLERANCE)):
            length_error("pages", info["body_pages"], float(pages), body_words, fmt)
    words = spec.get("words")
    if isinstance(words, (int, float)) and words > 0:
        if not (words * (1 - TOLERANCE) <= body_words <= words * (1 + TOLERANCE)):
            length_error("words", body_words, float(words), body_words, fmt)


# --- docx ------------------------------------------------------------------


def apply_page(section):
    from docx.shared import Mm

    section.page_width = Mm(210)
    section.page_height = Mm(297)
    section.left_margin = Mm(25)
    section.right_margin = Mm(25)
    section.top_margin = Mm(22)
    section.bottom_margin = Mm(22)


def shade_font(doc):
    from docx.oxml.ns import qn
    from docx.shared import Pt

    for name in ("Normal", "Heading 1", "Heading 2", "Heading 3"):
        style = doc.styles[name]
        style.font.name = "Arial"
        style.font.size = Pt({"Normal": 11, "Heading 1": 16, "Heading 2": 13, "Heading 3": 12}[name])
        style.element.rPr.rFonts.set(qn("w:eastAsia"), "Arial")


def add_page_number(section):
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn

    paragraph = section.footer.paragraphs[0]
    paragraph.alignment = 1
    run = paragraph.add_run()
    begin = OxmlElement("w:fldChar")
    begin.set(qn("w:fldCharType"), "begin")
    instr = OxmlElement("w:instrText")
    instr.set(qn("xml:space"), "preserve")
    instr.text = " PAGE "
    end = OxmlElement("w:fldChar")
    end.set(qn("w:fldCharType"), "end")
    run._r.append(begin)
    run2 = paragraph.add_run()
    run2._r.append(instr)
    run3 = paragraph.add_run()
    run3._r.append(end)


def write_docx(spec, blocks, refs, info, dest):
    from docx import Document
    from docx.enum.text import WD_ALIGN_PARAGRAPH
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    from docx.shared import Pt, RGBColor

    names = labels(spec.get("lang") or "en")
    doc = Document()
    shade_font(doc)
    apply_page(doc.sections[0])
    # No running header: a browser print put the date and the URL on every page.
    doc.sections[0].header.is_linked_to_previous = False
    doc.sections[0].footer.is_linked_to_previous = False

    def centered(text, size, bold=False, before=0, after=6):
        paragraph = doc.add_paragraph()
        paragraph.alignment = WD_ALIGN_PARAGRAPH.CENTER
        paragraph.paragraph_format.space_before = Pt(before)
        paragraph.paragraph_format.space_after = Pt(after)
        run = paragraph.add_run(text)
        run.bold = bold
        run.font.size = Pt(size)
        run.font.name = "Arial"
        run.font.color.rgb = RGBColor(0x1A, 0x19, 0x17)
        return paragraph

    centered(str(spec.get("title") or "Report"), 26, bold=True, before=150, after=12)
    subject = str(spec.get("subject") or "").strip()
    if subject:
        centered(subject, 14, before=6)
    student = str(spec.get("student") or "").strip() or "________"
    centered(f"{names['student']}: {student}", 12, before=28, after=4)
    centered(f"{names['date']}: {spec.get('date') or ''}", 12, before=4)
    doc.add_page_break()

    centered(names["contents"], 16, bold=True, before=0, after=12)
    field = doc.add_paragraph()
    begin = OxmlElement("w:fldChar")
    begin.set(qn("w:fldCharType"), "begin")
    begin.set(qn("w:dirty"), "true")
    instr = OxmlElement("w:instrText")
    instr.set(qn("xml:space"), "preserve")
    instr.text = ' TOC \\o "1-3" \\h \\z \\u '
    separate = OxmlElement("w:fldChar")
    separate.set(qn("w:fldCharType"), "separate")
    field.add_run()._r.append(begin)
    field.add_run()._r.append(instr)
    field.add_run()._r.append(separate)

    # The numbers typst put on the pages. The field above is what Word updates.
    printed = {title: page - 1 for _, title, page in info["toc"]}
    bookmarks = []
    for level, title, _page in info["toc"]:
        number = printed.get(title, _page)
        entry = doc.add_paragraph()
        tabs = OxmlElement("w:tabs")
        tab = OxmlElement("w:tab")
        tab.set(qn("w:val"), "right")
        tab.set(qn("w:leader"), "dot")
        tab.set(qn("w:pos"), "9350")
        tabs.append(tab)
        entry._p.get_or_add_pPr().append(tabs)
        entry.paragraph_format.left_indent = Pt(14 * (level - 1))
        anchor = f"_Toc{len(bookmarks) + 1}"
        bookmarks.append((title, anchor))
        link = OxmlElement("w:hyperlink")
        link.set(qn("w:anchor"), anchor)
        shown = OxmlElement("w:r")
        shown_text = OxmlElement("w:t")
        shown_text.text = title
        shown.append(shown_text)
        gap = OxmlElement("w:r")
        gap.append(OxmlElement("w:tab"))
        page_run = OxmlElement("w:r")
        page_text = OxmlElement("w:t")
        page_text.text = str(number)
        page_run.append(page_text)
        link.extend((shown, gap, page_run))
        entry._p.append(link)

    close = doc.add_paragraph()
    end = OxmlElement("w:fldChar")
    end.set(qn("w:fldCharType"), "end")
    close.add_run()._r.append(end)
    doc.add_page_break()

    heading_marks = {title: anchor for title, anchor in bookmarks}
    seen = set()

    def bookmark(paragraph, title):
        anchor = heading_marks.get(title)
        if not anchor or anchor in seen:
            return
        seen.add(anchor)
        start = OxmlElement("w:bookmarkStart")
        start.set(qn("w:id"), str(len(seen)))
        start.set(qn("w:name"), anchor)
        stop = OxmlElement("w:bookmarkEnd")
        stop.set(qn("w:id"), str(len(seen)))
        paragraph._p.insert(0, start)
        paragraph._p.append(stop)

    def add_pieces(paragraph, pieces):
        for kind, value in pieces:
            if kind == "cite":
                run = paragraph.add_run(f"[{value}]")
                run.font.superscript = True
                run.font.size = Pt(9)
                run.font.color.rgb = RGBColor(0x8A, 0x5A, 0x3C)
            elif kind in ("math", "display"):
                drawn = omml(value, kind == "display")
                if drawn:
                    from docx.oxml import parse_xml

                    paragraph._p.append(parse_xml(drawn))
                else:
                    paragraph.add_run(value).italic = True
            else:
                run = paragraph.add_run(value)
                run.bold = kind == "bold"
                run.italic = kind == "italic"
                if kind == "code":
                    run.font.name = "Consolas"

    for block in blocks:
        if block[0] == "heading":
            paragraph = doc.add_heading(block[2], level=block[1])
            bookmark(paragraph, block[2])
        elif block[0] == "paragraph":
            add_pieces(doc.add_paragraph(), block[1])
        elif block[0] == "display":
            paragraph = doc.add_paragraph()
            paragraph.alignment = WD_ALIGN_PARAGRAPH.CENTER
            add_pieces(paragraph, [("display", block[1])])
        elif block[0] == "code":
            paragraph = doc.add_paragraph()
            run = paragraph.add_run(block[1])
            run.font.name = "Consolas"
            run.font.size = Pt(9)
        elif block[0] == "list":
            style = "List Number" if block[1] else "List Bullet"
            for item in block[2]:
                add_pieces(doc.add_paragraph(style=style), item)
        elif block[0] == "table":
            width = max(len(row) for row in block[1])
            table = doc.add_table(rows=len(block[1]), cols=width)
            table.style = "Table Grid"
            for r, row in enumerate(block[1]):
                for c in range(width):
                    cell = table.cell(r, c)
                    cell.text = ""
                    if c < len(row):
                        add_pieces(cell.paragraphs[0], row[c])
            doc.add_paragraph()
    if refs["list"]:
        doc.add_heading(names["references"], level=1)
        for number, ref in enumerate(refs["list"], start=1):
            doc.add_paragraph(f"{number}. {place_label(ref)}", style="List Number")
    add_page_number(doc.sections[0])
    doc.save(dest)


def prepare(spec):
    title = str(spec.get("title") or "").strip()
    if not title:
        raise ReportError("a title is needed")
    markdown = strip_preamble(str(spec.get("markdown") or ""), title)
    if not markdown:
        raise ReportError("the report has no body. Write the sections in markdown, starting at the first heading.")
    check_hand_references(markdown)
    if not any(line.strip().startswith("#") for line in markdown.splitlines()):
        raise ReportError("the report needs headings, written as lines starting with ##, so the contents can list them")
    refs = {"list": [], "index": {}}
    harvest_reference_lines(markdown, refs)
    blocks = drop_written_references(parse_blocks(markdown, refs))
    # ## with no # above it is still the top of the contents, not section 0.1.
    levels = [block[1] for block in blocks if block[0] == "heading"]
    shift = min(levels) - 1 if levels else 0
    if shift:
        blocks = [("heading", block[1] - shift, block[2]) if block[0] == "heading" else block for block in blocks]
    if not any(block[0] == "heading" for block in blocks):
        raise ReportError("the report needs headings, written as lines starting with ##, so the contents can list them")
    return markdown, blocks, refs


def build(spec, dest):
    """Writes the report `spec` asks for to `dest` and returns how it laid out."""
    fmt = spec.get("format") or "pdf"
    if fmt not in ("pdf", "docx"):
        raise ReportError('format is "pdf" or "docx", whichever was asked for')
    markdown, blocks, refs = prepare(spec)
    with tempfile.TemporaryDirectory(prefix="dancho-report-") as work:
        pdf = os.path.join(work, "report.pdf")
        compile_pdf(typst_document(spec, blocks, refs), pdf)
        info = layout_of(pdf)
        check_length(spec, info, words_of(markdown))
        if fmt == "pdf":
            shutil.copyfile(pdf, dest)
        else:
            write_docx(spec, blocks, refs, info, dest)
    info["words"] = words_of(markdown)
    info["references"] = [place_label(ref) for ref in refs["list"]]
    return info


def main():
    spec = json.load(sys.stdin)
    try:
        build(spec, sys.argv[1])
    except ReportError as error:
        print(error, file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
