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
        bg="#14121a", elev="#1b1823", code="#17151e", inset="#231f2c",
        text="#e8e4f0", muted="#8b86a0", faint="#8a849e",
        accent="#ff8a4c", accent_ink="#ffc4a3", rust="#eb5757", ok="#6fcf97", warn="#f2c94c", pink="#f9a8d4",
        washes={"wash_ember": ("#ff8a4c", 0.13), "wash_rust": ("#eb5757", 0.13), "wash_green": ("#6fcf97", 0.12), "wash_pink": ("#f472b6", 0.14)},
    ),
    "light": dict(
        bg="#fbfaf8", elev="#ffffff", code="#f6f4f2", inset="#f1eef3",
        text="#1d1a24", muted="#6a657a", faint="#6e697f",
        accent="#b0440c", accent_ink="#8f3608", rust="#c0362c", ok="#2e7550", warn="#855f00", pink="#be185d",
        washes={"wash_ember": "#fcece2", "wash_rust": "#fbe8e6", "wash_green": "#e7f3ec", "wash_pink": "#fce7f3"},
    ),
}
ON_WASH = {"wash_ember": ("accent", "accent_ink", "text"), "wash_rust": ("rust", "text"), "wash_green": ("ok", "text"), "wash_pink": ("pink", "text")}

low = 0
for mode, t in MODES.items():
    grounds = {k: hx(t[k]) for k in ("bg", "elev", "code", "inset")}
    for name, w in t["washes"].items():
        grounds[name] = blend(hx(w[0]), w[1], hx(t["bg"])) if isinstance(w, tuple) else hx(w)
    print(f"== {mode}")
    for ink in ("text", "muted", "faint", "accent", "accent_ink", "rust", "ok", "warn", "pink"):
        row = []
        for g, gv in grounds.items():
            if g.startswith("wash") and ink not in ON_WASH[g]:
                continue
            r = ratio(hx(t[ink]), gv)
            low += r < 4.5
            row.append(f"{g} {r:.2f}{'' if r >= 4.5 else ' LOW'}")
        print(f"  {ink:10} " + "; ".join(row))
    for solid in ("accent", "rust", "ok"):
        r = ratio(hx(t["bg"]), hx(t[solid]))
        low += r < 4.5
        print(f"  bg on {solid:6} {r:.2f}{'' if r >= 4.5 else ' LOW'}")
print("pairs under 4.5:", low)
