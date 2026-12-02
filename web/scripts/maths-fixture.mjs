// Writes deploy/fixtures/maths.docx, a Word file from our own export for deploy/test_extract.py:
// cd web && node scripts/maths-fixture.mjs
import { writeFileSync } from "node:fs";
import { docxFromMarkdown } from "../src/lib/docx.ts";

const markdown = String.raw`# Invented formulas

Roots of a quadratic:

$$x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$$

A sum of squares:

$$\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6}$$

Inline, the radius $r_{max} = \sqrt[3]{\frac{3V}{4\pi}}$ stands between words, and $\sin \theta \le 1$.

$$\int_0^1 t^{2}\,dt = \lim_{h \to 0} \prod_{i=1}^{m} a_i^{(h)}$$

$$\left( \begin{matrix} p & q \\ r & s \end{matrix} \right) \binom{n}{2} \hat{y} + \vec{v} + \overline{AB} + \underbrace{u+w}_{two} \in \mathbb{R}$$

| Quantity | Formula |
| --- | --- |
| Distance | $d = \vert x_2 - x_1 \vert$ |
| Mean | $\bar{z} = \frac{1}{N} \sum_{j} z_j$ |
`;

writeFileSync(new URL("../../deploy/fixtures/maths.docx", import.meta.url), docxFromMarkdown(markdown, []));
