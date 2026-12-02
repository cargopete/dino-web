"""Word's equations (OMML) read back as LaTeX, for extract.py.

`write_out(root)` puts each equation in a plain run where it stands, so whatever
reads the text of paragraphs and cells afterwards sees it. An element with no
rule here still gives the text inside it.
"""

import re

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
M = "{http://schemas.openxmlformats.org/officeDocument/2006/math}"
# Tracked changes: what was taken out is no longer in the document.
GONE = (f"{W}del", f"{W}moveFrom")

SYMBOLS = dict(zip(
    "αβγδεϵζηθϑικλμνξπρσςτυφϕχψωΓΔΘΛΞΠΣΥΦΨΩ",
    "alpha beta gamma delta varepsilon epsilon zeta eta theta vartheta iota kappa lambda mu nu xi pi rho sigma "
    "varsigma tau upsilon varphi phi chi psi omega Gamma Delta Theta Lambda Xi Pi Sigma Upsilon Phi Psi Omega".split(),
))
SYMBOLS.update(zip(
    "∑∏∐∫∬∭∮⋃⋂±∓×÷⋅·∘≤≥≠≈≡∼≃∝∞∂∇∈∉⊂⊆⊃⊇∪∩∅∀∃¬∧∨→←↔⇒⇐⇔↦…⋯⋮⋱′∣∥⟨⟩⌊⌋⌈⌉",
    "sum prod coprod int iint iiint oint bigcup bigcap pm mp times div cdot cdot circ le ge ne approx equiv sim "
    "simeq propto infty partial nabla in notin subset subseteq supset supseteq cup cap emptyset forall exists neg "
    "wedge vee to leftarrow leftrightarrow Rightarrow Leftarrow Leftrightarrow mapsto ldots cdots vdots ddots "
    "prime mid parallel langle rangle lfloor rfloor lceil rceil".split(),
))
SYMBOLS = {char: f"\\{name} " for char, name in SYMBOLS.items()}
# A bare bar would be taken for a column of the Markdown table around it.
SYMBOLS.update({
    "|": r"\vert ", "‖": r"\Vert ", "−": "-", "\\": r"\backslash ", "{": r"\{", "}": r"\}", "$": r"\$", "%": r"\%",
    "#": r"\#", "&": r"\&", "_": r"\_", "^": r"\^{}", "~": r"\sim ", "\u00a0": " ", "\u2009": r"\,",
    # Invisible "apply function", "times" and friends.
    "\u2061": "", "\u2062": "", "\u2063": "", "\u2064": "", "\u200b": "",
})
ACCENTS = {
    "^": "hat", "\u0302": "hat", "ˆ": "hat", "~": "tilde", "\u0303": "tilde", "˜": "tilde", "ˉ": "bar",
    "\u0304": "bar", "¯": "bar", "\u0305": "overline", "‾": "overline", "→": "vec", "\u20d7": "vec",
    "˙": "dot", "\u0307": "dot", "¨": "ddot", "\u0308": "ddot", "ˇ": "check", "\u030c": "check",
    "˘": "breve", "\u0306": "breve", "´": "acute", "\u0301": "acute", "`": "grave", "\u0300": "grave",
}
BRACES = {"⏟": "underbrace", "⏞": "overbrace"}
FUNCTIONS = set(
    "arccos arcsin arctan arg cos cosh cot coth csc deg det dim exp gcd hom inf ker lg lim liminf limsup "
    "ln log max min Pr sec sin sinh sup tan tanh".split()
)
# Operators whose limits stand above and below them.
LIMITED = re.compile(r"\\(sum|prod|coprod|int|iint|iiint|oint|bigcup|bigcap|lim|liminf|limsup|max|min|sup|inf)$")
SCRIPTS = {"double-struck": "mathbb", "fraktur": "mathfrak", "script": "mathcal"}


def write_out(root):
    """Replaces every equation under `root` with a run holding `$latex$`, or
    `$$latex$$` for a displayed one."""
    from docx.oxml import OxmlElement

    found = [el for el in root.iter(f"{M}oMathPara", f"{M}oMath") if el.getparent().tag != f"{M}oMathPara"]
    for el in found:
        wrappers, parent = [], el.getparent()
        while parent is not None and parent.tag != f"{W}p":
            wrappers.append(parent)
            parent = parent.getparent()
        if any(w.tag in GONE for w in wrappers):
            continue
        if el.tag == f"{M}oMath":
            text = fenced(el, "$")
        else:
            text = " ".join(filter(None, (fenced(c, "$$") if c.tag == f"{M}oMath" else latex(c) for c in el)))
        run, t = OxmlElement("w:r"), OxmlElement("w:t")
        t.text = text
        run.append(t)
        if parent is None:
            # Maths standing between paragraphs needs one of its own to be read.
            holder = OxmlElement("w:p")
            holder.append(run)
            el.getparent().replace(el, holder)
            continue
        el.getparent().replace(el, run)
        # A paragraph's text skips runs inside insertions, fields and content
        # controls, so the equation is lifted out in front of the wrapper.
        outer = [w for w in wrappers if w.tag != f"{W}hyperlink"]
        if outer:
            outer[-1].addprevious(run)


def fenced(el, fence):
    body = latex(el).strip()
    return f"{fence}{body}{fence}" if body else ""


def latex(el):
    tag = el.tag
    if tag in GONE or tag.endswith("Pr"):
        return ""
    if tag in (f"{M}t", f"{W}t"):
        return escape(el.text or "")
    if tag == f"{M}r":
        return styled(el)
    rule = RULES.get(tag.removeprefix(M)) if tag.startswith(M) else None
    return rule(el) if rule else join(latex(c) for c in el)


def join(parts):
    out = ""
    for part in parts:
        # `\alpha` followed by `x` must not become `\alphax`.
        if part[:1].isalpha() and re.search(r"\\[A-Za-z]+$", out):
            out += " "
        out += part
    return out


def escape(text):
    return join(SYMBOLS.get(char, char) for char in text)


def styled(run):
    body = join(latex(c) for c in run)
    props = run.find(f"{M}rPr")
    if props is None or not body:
        return body
    raw = "".join(t.text or "" for t in run.iter(f"{M}t", f"{W}t")).replace("\u00a0", " ")
    script, style = value(props, "scr"), value(props, "sty")
    if script in SCRIPTS:
        return f"\\{SCRIPTS[script]}{{{body}}}"
    if style == "b":
        return f"\\mathbf{{{body}}}"
    normal = props.find(f"{M}nor") is not None
    if not (normal or style == "p") or not re.search(r"[^\W\d_]", raw) or any(c in SYMBOLS for c in raw if c != " "):
        return body
    if raw in FUNCTIONS:
        return f"\\{raw}"
    return f"\\text{{{body}}}" if normal or " " in raw else f"\\mathrm{{{body}}}"


def value(el, name, default=None):
    """The `m:val` of the property `name` somewhere under `el`."""
    found = next(el.iter(f"{M}{name}"), None) if el is not None else None
    return default if found is None else found.get(f"{M}val", "")


def prop(el, name, default=None):
    return value(el.find(f"{el.tag}Pr"), name, default)


def part(el, name):
    child = el.find(f"{M}{name}")
    return "" if child is None else latex(child).strip()


def base(text):
    """`text` braced if a script after it would otherwise take only its end."""
    return text if re.fullmatch(r".|\\[A-Za-z]+|\\math\w+\{\w+\}", text) else f"{{{text}}}"


def scripts(sub, sup):
    return (f"_{{{sub}}}" if sub else "") + (f"^{{{sup}}}" if sup else "")


def fraction(el):
    num, den, kind = part(el, "num"), part(el, "den"), prop(el, "type")
    if kind == "noBar":
        return f"\\genfrac{{}}{{}}{{0pt}}{{}}{{{num}}}{{{den}}}"
    if kind in ("lin", "skw"):
        return f"{{{num}}}/{{{den}}}"
    return f"\\frac{{{num}}}{{{den}}}"


def root(el):
    degree = part(el, "deg")
    return f"\\sqrt{f'[{degree}]' if degree else ''}{{{part(el, 'e')}}}"


def nary(el):
    operator = escape(prop(el, "chr") or "∫").strip()
    return f"{operator}{scripts(part(el, 'sub'), part(el, 'sup'))} {part(el, 'e')}"


def delimited(el):
    def fence(name, default):
        char = prop(el, name, default)
        return escape(char).strip() if char else "."

    separator = escape(prop(el, "sepChr", "|"))
    inner = separator.join(latex(e).strip() for e in el.findall(f"{M}e"))
    return f"\\left{fence('begChr', '(')} {inner} \\right{fence('endChr', ')')}"


def limit(el, below):
    body, lim = part(el, "e"), part(el, "lim")
    if body in (r"\underbrace", r"\overbrace"):
        return body
    brace = re.fullmatch(r"(.*)[⏟⏞]", body)
    if brace:
        return f"\\{'underbrace' if below else 'overbrace'}{{{brace[1]}}}{scripts(lim if below else '', '' if below else lim)}"
    if lim in BRACES:
        return f"\\{BRACES[lim]}{{{body}}}"
    # Our export nests the lower limit inside the upper one: both belong to the operator.
    if LIMITED.match(body.split("_{")[0]):
        return body + scripts(lim if below else "", "" if below else lim)
    if re.match(r"\\(under|over)brace\{", body):
        return body + scripts(lim if below else "", "" if below else lim)
    return f"\\{'underset' if below else 'overset'}{{{lim}}}{{{body}}}"


def accent(el):
    mark, body = prop(el, "chr", "\u0302"), part(el, "e")
    if mark in ACCENTS:
        return f"\\{ACCENTS[mark]}{{{body}}}"
    return f"\\overset{{{escape(mark)}}}{{{body}}}"


def grouped(el):
    mark, top = prop(el, "chr", "⏟"), prop(el, "pos") == "top"
    body = part(el, "e")
    if mark in BRACES:
        return f"\\{BRACES[mark]}{{{body}}}"
    return f"\\{'overset' if top else 'underset'}{{{escape(mark).strip()}}}{{{body}}}"


def matrix(el):
    rows = (" & ".join(latex(e).strip() for e in row.findall(f"{M}e")) for row in el.findall(f"{M}mr"))
    return "\\begin{matrix} " + r" \\ ".join(rows) + " \\end{matrix}"


def equations(el):
    # In an equation array `&` marks where the lines align.
    rows = (latex(e).strip().replace(r"\&", "&") for e in el.findall(f"{M}e"))
    return "\\begin{aligned} " + r" \\ ".join(rows) + " \\end{aligned}"


RULES = {
    "f": fraction,
    "rad": root,
    "sSup": lambda el: f"{base(part(el, 'e'))}^{{{part(el, 'sup')}}}",
    "sSub": lambda el: f"{base(part(el, 'e'))}_{{{part(el, 'sub')}}}",
    "sSubSup": lambda el: f"{base(part(el, 'e'))}_{{{part(el, 'sub')}}}^{{{part(el, 'sup')}}}",
    "sPre": lambda el: f"{{}}_{{{part(el, 'sub')}}}^{{{part(el, 'sup')}}}{base(part(el, 'e'))}",
    "nary": nary,
    "d": delimited,
    "func": lambda el: join((part(el, "fName"), "{" + part(el, "e") + "}")),
    "limLow": lambda el: limit(el, True),
    "limUpp": lambda el: limit(el, False),
    "acc": accent,
    "bar": lambda el: f"\\{'overline' if prop(el, 'pos') == 'top' else 'underline'}{{{part(el, 'e')}}}",
    "groupChr": grouped,
    "m": matrix,
    "eqArr": equations,
    "borderBox": lambda el: f"\\boxed{{{part(el, 'e')}}}",
}
