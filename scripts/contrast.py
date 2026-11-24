"""WCAG contrast of the web app's colour tokens, both modes. Run after changing globals.css."""


def hx(c):
    c = c.lstrip("#")
    return tuple(int(c[i : i + 2], 16) / 255 for i in (0, 2, 4))


def lum(c):
    def ch(v):
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4

    r, g, b = map(ch, c)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(a, b):
    la, lb = lum(a), lum(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def blend(fg, a, bg):
    return tuple(f * a + b * (1 - a) for f, b in zip(fg, bg))


MODES = {
    "dark": dict(
        bg="#15120f", elev="#1d1915", code="#191612", inset="#26211b",
        text="#ece4d6", muted="#b3a58f", faint="#9a8f7e",
        accent="#a99cc8", accent_ink="#d3cae6", person="#dd9a6b", person_ink="#f0c7a6",
        rust="#e07060", ok="#93b88c", warn="#d4b46a", pink="#f9a8d4",
        washes={
            "wash_lavender": ("#a99cc8", 0.13), "wash_person": ("#dd9a6b", 0.12), "wash_rust": ("#e07060", 0.13),
            "wash_green": ("#93b88c", 0.12), "wash_pink": ("#f472b6", 0.14),
        },
    ),
    "light": dict(
        bg="#fbf9f6", elev="#ffffff", code="#f6f2ec", inset="#f1ece4",
        text="#2b2722", muted="#6b5c45", faint="#6a6258",
        accent="#5f4f8e", accent_ink="#4b3d75", person="#9a5528", person_ink="#7d4119",
        rust="#b8432f", ok="#3f6f45", warn="#7a5c14", pink="#be185d",
        washes={
            "wash_lavender": "#efecf6", "wash_person": "#f8ece2", "wash_rust": "#f9e7e3",
            "wash_green": "#e9f1e7", "wash_pink": "#fce7f3",
        },
    ),
}
ON_WASH = {
    "wash_lavender": ("accent", "accent_ink", "text"),
    "wash_person": ("person", "person_ink", "text"),
    "wash_rust": ("rust", "text"),
    "wash_green": ("ok", "text"),
    "wash_pink": ("pink", "text"),
}
INKS = ("text", "muted", "faint", "accent", "accent_ink", "person", "person_ink", "rust", "ok", "warn", "pink")

low = 0
for mode, t in MODES.items():
    grounds = {k: hx(t[k]) for k in ("bg", "elev", "code", "inset")}
    for name, w in t["washes"].items():
        grounds[name] = blend(hx(w[0]), w[1], hx(t["bg"])) if isinstance(w, tuple) else hx(w)
    print(f"== {mode}")
    for ink in INKS:
        row = []
        for g, gv in grounds.items():
            if g.startswith("wash") and ink not in ON_WASH[g]:
                continue
            r = ratio(hx(t[ink]), gv)
            low += r < 4.5
            row.append(f"{g} {r:.2f}{'' if r >= 4.5 else ' LOW'}")
        print(f"  {ink:10} " + "; ".join(row))
    for solid in ("accent", "person", "rust", "ok"):
        r = ratio(hx(t["bg"]), hx(t[solid]))
        low += r < 4.5
        print(f"  bg on {solid:6} {r:.2f}{'' if r >= 4.5 else ' LOW'}")
print("pairs under 4.5:", low)
