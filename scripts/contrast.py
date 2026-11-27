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
        bg="#110a0d", elev="#1c1422", code="#160e14", inset="#2a1b33",
        text="#f9e5c2", muted="#c9c3bb", faint="#c2b8a8",
        accent="#c9a8d4", accent_ink="#e2d0ea", person="#e89a78", person_ink="#f3c4a8",
        rust="#f08a78", ok="#8fcb8a", warn="#e0c07a", pink="#f3a8d0",
        hide="#a47eb2", spot="#110a0d",
        washes={
            "wash_lavender": ("#a47eb2", 0.18), "wash_person": ("#cc6847", 0.16), "wash_rust": ("#e07060", 0.16),
            "wash_green": ("#8fcb8a", 0.14), "wash_pink": ("#f3a8d0", 0.14),
        },
    ),
    "light": dict(
        bg="#fbf1dd", elev="#fffbf3", code="#f6e9d2", inset="#f3e2c8",
        text="#110a0d", muted="#5a534e", faint="#5e574f",
        accent="#503d6a", accent_ink="#3f2e58", person="#8a3e28", person_ink="#6f2f1c",
        rust="#a33a28", ok="#2f6a3a", warn="#7a5410", pink="#9b1858",
        hide="#503d6a", spot="#fbf1dd",
        washes={
            "wash_lavender": "#ede4f2", "wash_person": "#f8e4d8", "wash_rust": "#f8e0d8",
            "wash_green": "#e5f0e4", "wash_pink": "#f8e3ee",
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
    # A hide wash carries spot-coloured marks, and hide is also a purple ink on the page.
    for name, (fg, ground) in {"spot on hide": ("spot", "hide"), "hide on bg": ("hide", "bg")}.items():
        r = ratio(hx(t[fg]), hx(t[ground]))
        low += r < 4.5
        print(f"  {name:12} {r:.2f}{'' if r >= 4.5 else ' LOW'}")
print("pairs under 4.5:", low)
raise SystemExit(1 if low else 0)
