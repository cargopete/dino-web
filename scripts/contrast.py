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
        bg="#14110d", elev="#1c1813", code="#18140f", inset="#241f18",
        text="#ece9e3", muted="#c4a882", faint="#9a958d",
        accent="#b79be0", accent_ink="#d9c9f2", person="#e8944a", person_ink="#f4c08f",
        rust="#eb5757", ok="#8fbf8a", warn="#d8b45a", pink="#f9a8d4",
        washes={
            "wash_lavender": ("#b79be0", 0.13), "wash_person": ("#e8944a", 0.13), "wash_rust": ("#eb5757", 0.13),
            "wash_green": ("#8fbf8a", 0.12), "wash_pink": ("#f472b6", 0.14),
        },
    ),
    "light": dict(
        bg="#fbfaf8", elev="#ffffff", code="#f6f3ee", inset="#f2efea",
        text="#2a2824", muted="#6e5534", faint="#6a655e",
        accent="#6a3fa8", accent_ink="#55308a", person="#a3521a", person_ink="#85410f",
        rust="#c0362c", ok="#3c7343", warn="#7d5c0c", pink="#be185d",
        washes={
            "wash_lavender": "#f1ebf9", "wash_person": "#fbece0", "wash_rust": "#fbe8e6",
            "wash_green": "#e9f2e8", "wash_pink": "#fce7f3",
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
