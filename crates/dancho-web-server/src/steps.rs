//! Checks that each step of a worked sum in a reply gives the next.
//!
//! An answer once carried f'''(8) ≈ 0.0011468 into an error bound it gave as
//! 0.0065104, which only 0.0014468 gives.

const MAX_LISTED: usize = 3;

/// How the trace note on such a reply begins.
pub const WRONG: &str = "steps in the answer that do not add up";

/// The values a figure written to some places can stand for, rounded or cut
/// down: 0.0011468 is anything from 0.0011467 to 0.0011469.
#[derive(Clone, Copy, Debug)]
struct Span {
    low: f64,
    high: f64,
}

impl Span {
    fn exact(value: f64) -> Self {
        Self {
            low: value,
            high: value,
        }
    }

    fn of(values: [f64; 4]) -> Option<Self> {
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (low.is_finite() && high.is_finite()).then_some(Self { low, high })
    }

    fn is_exact(self) -> bool {
        self.high <= self.low
    }

    fn add(self, other: Self) -> Self {
        Self {
            low: self.low + other.low,
            high: self.high + other.high,
        }
    }

    fn neg(self) -> Self {
        Self {
            low: -self.high,
            high: -self.low,
        }
    }

    fn mul(self, o: Self) -> Option<Self> {
        Self::of([
            self.low * o.low,
            self.low * o.high,
            self.high * o.low,
            self.high * o.high,
        ])
    }

    fn div(self, o: Self) -> Option<Self> {
        if o.low <= 0.0 && o.high >= 0.0 {
            return None;
        }
        self.mul(Self {
            low: 1.0 / o.high,
            high: 1.0 / o.low,
        })
    }

    fn pow(self, exponent: Self) -> Option<Self> {
        if self.low > 0.0 {
            return Self::of([
                self.low.powf(exponent.low),
                self.low.powf(exponent.high),
                self.high.powf(exponent.low),
                self.high.powf(exponent.high),
            ]);
        }
        let n = exponent.low;
        if !exponent.is_exact() || n.fract() != 0.0 || !(0.0..=64.0).contains(&n) {
            return None;
        }
        let (a, b) = (self.low.powf(n), self.high.powf(n));
        let low = if n % 2.0 == 0.0 && self.low < 0.0 && self.high > 0.0 {
            0.0
        } else {
            a.min(b)
        };
        Some(Self {
            low,
            high: a.max(b),
        })
    }

    fn factorial(self) -> Option<Self> {
        let n = self.low;
        if !self.is_exact() || n.fract() != 0.0 || !(0.0..=20.0).contains(&n) {
            return None;
        }
        let (mut product, mut k) = (1.0, 2.0);
        while k <= n {
            product *= k;
            k += 1.0;
        }
        Some(Self::exact(product))
    }

    /// Whether the two can be one value, give or take the float's own error.
    fn meets(self, other: Self) -> bool {
        let slack = 1e-9 * self.high.abs().max(other.high.abs()).max(1e-300);
        self.low <= other.high + slack && other.low <= self.high + slack
    }

    fn middle(self) -> f64 {
        f64::midpoint(self.low, self.high)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    /// A number as written: its value, its places after the point, and its digits.
    Num(f64, u32, usize),
    Op(char),
    Frac,
    Sqrt,
    Pi,
    Eq,
    Approx,
    /// A relation or gap that ends a step without saying it equals the next.
    Break,
    /// Anything a sum of figures does not hold: a letter, a unit, a percent sign.
    Bad,
}

/// What a backslash command stands for in a sum.
fn command(name: &str) -> Option<Tok> {
    Some(match name {
        "cdot" | "times" => Tok::Op('*'),
        "div" => Tok::Op('/'),
        "frac" | "dfrac" | "tfrac" => Tok::Frac,
        "sqrt" => Tok::Sqrt,
        "pi" => Tok::Pi,
        "approx" => Tok::Approx,
        "le" | "leq" | "ge" | "geq" | "lt" | "gt" | "ne" | "neq" | "sim" | "to" | "quad"
        | "qquad" | "implies" | "iff" | "rightarrow" | "Rightarrow" | "Longrightarrow"
        | "longrightarrow" | "equiv" | "therefore" => Tok::Break,
        // Spacing and sizing, and a box drawn round a result.
        "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "Bigl" | "Bigr" | "displaystyle"
        | "boxed" => return None,
        _ => Tok::Bad,
    })
}

/// The tokens of one stretch of maths, each with where it starts and ends.
fn tokens(math: &str) -> Vec<(Tok, usize, usize)> {
    let bytes = math.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < math.len() {
        let start = i;
        let c = math[i..].chars().next().unwrap_or(' ');
        let rest = &math[i..];
        if c.is_ascii_digit() || (c == '.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let mut digits = String::new();
            let mut places = None;
            while i < math.len() {
                let b = bytes[i];
                if b.is_ascii_digit() {
                    digits.push(char::from(b));
                    places = places.map(|p: u32| p + 1);
                    i += 1;
                } else if places.is_none()
                    && (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
                {
                    digits.push('.');
                    places = Some(0);
                    i += 1;
                } else if places.is_none()
                    && math[i..].starts_with("{,}")
                    && bytes.get(i + 3).is_some_and(u8::is_ascii_digit)
                {
                    digits.push('.');
                    places = Some(0);
                    i += 3;
                } else {
                    break;
                }
            }
            let value = digits.parse().unwrap_or(f64::NAN);
            let written = digits.chars().filter(char::is_ascii_digit).count();
            out.push((Tok::Num(value, places.unwrap_or(0), written), start, i));
            continue;
        }
        let mut len = c.len_utf8();
        let tok = match c {
            '\\' => {
                let name: String = rest[1..]
                    .chars()
                    .take_while(char::is_ascii_alphabetic)
                    .collect();
                if name.is_empty() {
                    // \, \; \! and \\ are spaces and line breaks; \% and \$ are not sums.
                    len = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                    match rest[1..].chars().next() {
                        Some(',' | ';' | '!' | ':' | ' ' | '\\') => None,
                        _ => Some(Tok::Bad),
                    }
                } else {
                    len = 1 + name.len();
                    command(&name)
                }
            }
            ' ' | '\t' | '\n' | '&' => None,
            '+' | '*' | '/' | '^' | '!' | '(' | ')' | '[' | ']' | '{' | '}' => Some(Tok::Op(c)),
            '-' | '−' => Some(Tok::Op('-')),
            '·' | '×' | '⋅' => Some(Tok::Op('*')),
            '÷' => Some(Tok::Op('/')),
            'π' => Some(Tok::Pi),
            '=' => Some(Tok::Eq),
            '≈' => Some(Tok::Approx),
            ',' | ';' | '.' | ':' | '<' | '>' | '≤' | '≥' | '≠' | '→' | '⇒' | '∼' => {
                Some(Tok::Break)
            }
            _ => Some(Tok::Bad),
        };
        i += len;
        if let Some(tok) = tok {
            out.push((tok, start, i));
        }
    }
    out
}

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.at).copied()
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.peek();
        self.at += 1;
        tok
    }

    fn eat(&mut self, op: char) -> Option<()> {
        (self.next()? == Tok::Op(op)).then_some(())
    }

    fn expr(&mut self) -> Option<Span> {
        let mut value = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek() {
            self.at += 1;
            let term = self.term()?;
            value = value.add(if op == '-' { term.neg() } else { term });
        }
        Some(value)
    }

    fn term(&mut self) -> Option<Span> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op('*')) => {
                    self.at += 1;
                    value = value.mul(self.unary()?)?;
                }
                Some(Tok::Op('/')) => {
                    self.at += 1;
                    value = value.div(self.unary()?)?;
                }
                // 2(3) and 2\sqrt{2} multiply; 2\frac{1}{2} may be two and a half, so it is left alone.
                Some(Tok::Op('(') | Tok::Sqrt | Tok::Pi) => value = value.mul(self.power()?)?,
                Some(Tok::Frac) if !matches!(self.toks[self.at - 1], Tok::Num(..)) => {
                    value = value.mul(self.power()?)?;
                }
                _ => return Some(value),
            }
        }
    }

    fn unary(&mut self) -> Option<Span> {
        match self.peek()? {
            Tok::Op('-') => {
                self.at += 1;
                Some(self.unary()?.neg())
            }
            Tok::Op('+') => {
                self.at += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Option<Span> {
        let mut base = self.atom()?;
        while self.peek() == Some(Tok::Op('!')) {
            self.at += 1;
            base = base.factorial()?;
        }
        if self.peek() == Some(Tok::Op('^')) {
            self.at += 1;
            let exponent = self.argument()?;
            return base.pow(exponent);
        }
        Some(base)
    }

    /// What \frac, \sqrt and ^ take: a group, or one digit, as \frac16 is a sixth.
    fn argument(&mut self) -> Option<Span> {
        match self.next()? {
            Tok::Op('{') => {
                let value = self.expr()?;
                self.eat('}')?;
                Some(value)
            }
            Tok::Num(value, 0, 1) => Some(Span::exact(value)),
            _ => None,
        }
    }

    fn atom(&mut self) -> Option<Span> {
        match self.next()? {
            Tok::Num(value, places, _) => {
                if places == 0 {
                    return Some(Span::exact(value));
                }
                let unit = 10f64.powi(-i32::try_from(places).ok()?);
                Some(Span {
                    low: value - unit,
                    high: value + unit,
                })
            }
            Tok::Pi => Some(Span::exact(std::f64::consts::PI)),
            Tok::Op(open @ ('(' | '[' | '{')) => {
                let value = self.expr()?;
                self.eat(match open {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                })?;
                Some(value)
            }
            Tok::Frac => {
                // \frac16 is read as one number, 16.
                if let Some(Tok::Num(value, 0, 2)) = self.peek() {
                    self.at += 1;
                    return Span::exact((value / 10.0).trunc()).div(Span::exact(value % 10.0));
                }
                let top = self.argument()?;
                top.div(self.argument()?)
            }
            Tok::Sqrt => {
                let root = if self.peek() == Some(Tok::Op('[')) {
                    self.at += 1;
                    let n = self.expr()?;
                    self.eat(']')?;
                    n
                } else {
                    Span::exact(2.0)
                };
                let radicand = self.argument()?;
                if radicand.low < 0.0 || !root.is_exact() || root.low < 1.0 {
                    return None;
                }
                radicand.pow(Span::exact(1.0 / root.low))
            }
            _ => None,
        }
    }
}

/// One side of a step: its value, and whether it is a lone figure, which is
/// what a step's result usually is.
struct Side<'a> {
    text: &'a str,
    value: Span,
    /// The figure as written, when the side is a single number.
    figure: Option<Figure<'a>>,
}

#[derive(Clone, Copy)]
struct Figure<'a> {
    text: &'a str,
    places: u32,
    /// Written as 6.66 × 10^{-9}.
    scientific: bool,
}

/// A boxed result without its box's braces.
fn unbraced(text: &str) -> &str {
    text.strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .unwrap_or(text)
}

fn side<'a>(math: &'a str, toks: &[(Tok, usize, usize)]) -> Option<Side<'a>> {
    let (first, last) = (toks.first()?, toks.last()?);
    let kinds: Vec<Tok> = toks.iter().map(|t| t.0).collect();
    let mut parser = Parser {
        toks: &kinds,
        at: 0,
    };
    let value = parser.expr()?;
    if parser.at != kinds.len() {
        return None;
    }
    let mut core: Vec<Tok> = kinds
        .iter()
        .copied()
        .filter(|t| !matches!(t, Tok::Op('{' | '}')))
        .collect();
    if core.first() == Some(&Tok::Op('-')) {
        core.remove(0);
    }
    let text = math[first.1..last.2].trim();
    let figure = match core.as_slice() {
        [Tok::Num(_, places, _)] => Some(Figure {
            text: unbraced(text),
            places: *places,
            scientific: false,
        }),
        [
            Tok::Num(_, places, _),
            Tok::Op('*'),
            Tok::Num(ten, 0, 2),
            Tok::Op('^'),
            rest @ ..,
        ] if (*ten - 10.0).abs() < 0.5
            && matches!(
                rest,
                [Tok::Num(_, 0, _)] | [Tok::Op('-'), Tok::Num(_, 0, _)]
            ) =>
        {
            Some(Figure {
                text: unbraced(text),
                places: *places,
                scientific: true,
            })
        }
        _ => None,
    };
    Some(Side {
        text,
        value,
        figure,
    })
}

fn shown(value: f64, places: u32, scientific: bool) -> String {
    let places = usize::try_from(places).unwrap_or(6);
    if scientific {
        let shown = format!("{value:.places$e}");
        let (mantissa, power) = shown.split_once('e').unwrap_or((&shown, "0"));
        return format!("${mantissa}\\times10^{{{power}}}$");
    }
    if places > 0 {
        return format!("{value:.places$}");
    }
    let shown = format!("{value:.6}");
    shown.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The steps in `math` whose two sides cannot be one value.
fn wrong_in(math: &str, wrong: &mut Vec<WrongStep>) {
    let toks = tokens(math);
    let mut sides: Vec<(Option<Side>, Option<Tok>)> = Vec::new();
    let mut from = 0;
    for (i, (tok, ..)) in toks.iter().enumerate() {
        if matches!(tok, Tok::Eq | Tok::Approx | Tok::Break) {
            sides.push((side(math, &toks[from..i]), Some(*tok)));
            from = i + 1;
        }
    }
    sides.push((side(math, &toks[from..]), None));
    for pair in sides.windows(2) {
        let [(Some(left), Some(relation)), (Some(right), _)] = pair else {
            continue;
        };
        // An expression against its result; under ≈ the result must say its places.
        let (worked, result) = match (left.figure, right.figure) {
            (None, Some(_)) => (left, right),
            (Some(_), None) => (right, left),
            (None, None) if *relation == Tok::Eq => (left, right),
            _ => continue,
        };
        let (stated, scientific) = result
            .figure
            .map_or((0, false), |f| (f.places, f.scientific));
        if *relation == Tok::Approx && stated == 0 {
            continue;
        }
        if *relation == Tok::Break || worked.value.meets(result.value) {
            continue;
        }
        wrong.push(WrongStep {
            worked: format!("${}$", worked.text),
            about: shown(worked.value.middle(), stated, scientific),
            stated: match result.figure {
                Some(f) if !f.scientific => f.text.to_owned(),
                Some(f) => format!("${}$", f.text),
                None => format!("${}$", result.text),
            },
        });
    }
}

/// The stretches of LaTeX in `text`, outside code.
fn maths(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    let mut in_code = false;
    while !rest.is_empty() {
        if rest.starts_with("```") {
            in_code = !in_code;
            rest = &rest[3..];
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if in_code {
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let (open, close) = if rest.starts_with("$$") {
            ("$$", "$$")
        } else if rest.starts_with("\\[") {
            ("\\[", "\\]")
        } else if rest.starts_with("\\(") {
            ("\\(", "\\)")
        } else if c == '$' {
            ("$", "$")
        } else {
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let inner = &rest[open.len()..];
        let Some(end) = inner.find(close) else {
            break;
        };
        let math = &inner[..end];
        if open == "$" && math.contains("\n\n") {
            rest = inner;
            continue;
        }
        out.push(math);
        rest = &inner[end + close.len()..];
    }
    out
}

/// A step whose working does not give the result it is set equal to.
#[derive(Debug, PartialEq)]
pub struct WrongStep {
    /// The working, in LaTeX between $ signs.
    pub worked: String,
    /// What it does come to, to the places the result is written to.
    pub about: String,
    /// The result as written.
    pub stated: String,
}

/// The steps of the working in `reply`, written in LaTeX, that do not give
/// what they are set equal to.
pub fn wrong_steps(reply: &str) -> Vec<WrongStep> {
    let mut wrong = Vec::new();
    for math in maths(reply) {
        wrong_in(math, &mut wrong);
    }
    wrong.dedup();
    wrong.truncate(MAX_LISTED);
    wrong
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(reply: &str) -> Vec<String> {
        wrong_steps(reply)
            .into_iter()
            .map(|s| format!("{} comes to about {}, not {}", s.worked, s.about, s.stated))
            .collect()
    }

    /// The answer to X3 of the v2 benchmark on 1.0.5.
    const TAYLOR: &str = r"Therefore,

$$\sqrt{9.1}\approx L(9.1)=3+\frac16(0.1)\approx \boxed{3.0167}.$$

$$p_2(x)=2+\frac1{12}(x-8)-\frac1{288}(x-8)^2.$$

- **First-degree estimate:** since $|f''(c)|\le \frac1{144}$ on $(8,11)$,

  $$|R_1(11)|\le \frac{1}{144\cdot2!}(11-8)^2=\boxed{0.03125}.$$

- **Second-degree estimate:** since $f'''(x)=\frac{10}{27x^{8/3}}$ and its maximum on $(8,11)$ is $f'''(8)\approx0.0011468$,

  $$|R_2(11)|\le\frac{0.0011468}{3!}(11-8)^3\approx\boxed{0.0065104}.$$";

    #[test]
    fn a_wrong_intermediate_value_is_found_and_the_right_steps_are_not() {
        assert_eq!(
            wrong(TAYLOR),
            ["$\\frac{0.0011468}{3!}(11-8)^3$ comes to about 0.0051606, not 0.0065104"]
        );
        let right = TAYLOR.replace("0.0011468", "0.0014468");
        assert!(wrong(&right).is_empty(), "{:?}", wrong(&right));
    }

    #[test]
    fn rounded_figures_carried_into_a_step_are_not_flagged() {
        for fine in [
            r"$\frac{0.00145}{6}\cdot 27 \approx 0.0065104$",
            r"$$\frac{10}{27\cdot 256}\approx 0.0014468$$",
            r"$3+\frac{1}{6}\cdot 0.1 = 3.0166$",
            r"$\sqrt{2}\approx 1.414$ and $\sqrt[3]{11} \approx 2.224$",
            r"$\pi \cdot 2^2 \approx 12.57$, $2{,}5 \cdot 4 = 10$",
            r"$\frac{1}{3} \approx 0.33$ so $(1.5)^2 = 2.25$ and $-3 + 5 = 2$",
            r"\[ 2 \times 10^{-3} \approx 0.0024 \]",
            r"$\sqrt{9.1} \approx 3$",
        ] {
            assert!(wrong(fine).is_empty(), "{fine}: {:?}", wrong(fine));
        }
    }

    #[test]
    fn steps_that_are_not_plain_sums_are_left_alone() {
        for other in [
            r"$x = 2.5$ and $2x = 6$",
            r"$f(8) = 2 = 0.5$",
            r"$5 \text{ cm} = 0.05 \text{ m}$",
            r"$40\% = 0.4$ and $1\,000 = 10^3$",
            r"$2\frac{1}{2} = 2.5$",
            r"$(8,11)$ and $0.1 < 0.2 = 0.3$",
            r"$\lim_{n\to\infty} a_n = 0.5$",
            "```quiz\n{\"q\": \"$2+2 = 5$\"}\n```",
            r"It costs $5 and the other $7, so $12 in all.",
        ] {
            assert!(wrong(other).is_empty(), "{other}: {:?}", wrong(other));
        }
    }

    /// G4 of the v2 benchmark on 1.0.2: sin 10° from its Maclaurin polynomial.
    #[test]
    fn a_wrong_result_in_powers_of_ten_is_found() {
        let reply = r"\[\frac{\pi}{18}-\frac{(\pi/18)^3}{6}+\frac{(\pi/18)^5}{120}
\approx \boxed{0.1736468}.\]
\[\left|R_5\!\left(\frac{\pi}{18}\right)\right| \le \frac{(\pi/18)^7}{5040}
\approx \boxed{6.66\times10^{-9}}.\]
\[|x|\le(0.504)^{1/7}\approx\boxed{0.907}.\]";
        assert_eq!(
            wrong(reply),
            [
                r"$\frac{\pi}{18}-\frac{(\pi/18)^3}{6}+\frac{(\pi/18)^5}{120}$ comes to about 0.1736482, not 0.1736468",
                r"$\frac{(\pi/18)^7}{5040}$ comes to about $9.79\times10^{-10}$, not $6.66\times10^{-9}$",
            ]
        );
    }

    #[test]
    fn a_wrong_step_between_two_sums_is_found() {
        assert_eq!(
            wrong(r"$$\frac{3}{4} + \frac{1}{4} = 2^{2}$$"),
            ["$\\frac{3}{4} + \\frac{1}{4}$ comes to about 1, not $2^{2}$"]
        );
        assert_eq!(
            wrong(r"$12 \cdot 0.15 = 2.4$"),
            ["$12 \\cdot 0.15$ comes to about 1.8, not 2.4"]
        );
    }
}
